# Local build helpers for the KONKR handheld on this Mac.
#
#   make            build the incremental AOT (diag) APK
#   make push       build it and install it over the app on the device
#   make run        push it and launch the diag app
#   make logs       follow the diag app's logcat (needs it running)
#   make test       run every Rust test in the Linux `container` (EGL included)
#   make test-one   run runtime tests matching FILTER=name in that container
#   make fmt        format the Rust code
#   make fmt-check  fail if anything is unformatted
#   make clean      drop Gradle outputs, generated assets and Rust incremental caches
#   make distclean  clean plus the whole Rust target and the prebuilt core libs
#
# Cargo and Gradle do the caching: an unchanged tree rebuilds quickly.

# Toolchain and SDK used for the arm64 Android build (see AGENTS.md).
RUST_TOOLCHAIN := $(HOME)/.rustup/toolchains/1.96-aarch64-apple-darwin/bin
ANDROID_HOME ?= $(HOME)/Library/Android/sdk
ANDROID_NDK_HOME ?= $(ANDROID_HOME)/ndk/27.2.12479018
JAVA_HOME ?= /Library/Java/JavaVirtualMachines/temurin-17.jdk/Contents/Home
export ANDROID_HOME ANDROID_NDK_HOME JAVA_HOME
export PATH := $(RUST_TOOLCHAIN):$(HOME)/.cargo/bin:$(ANDROID_HOME)/platform-tools:/opt/homebrew/bin:$(PATH)

# Device: the Retroid over the tailnet by default; override with SERIAL= on USB,
# or SERIAL= to let adb pick its only connected device.
SERIAL ?= 100.87.240.17:5555
ADB ?= adb
ADB_ARGS := $(if $(SERIAL),-s $(SERIAL),)

APK := android/app/build/outputs/apk/aot/app-aot.apk
APP_ID := fyi.slot.konkr.diag

# Linux runner container for the EGL/runtime tests (see AGENTS.md).
CONTAINER ?= slot-tests

.DEFAULT_GOAL := apk
.PHONY: apk push run logs test test-one fmt fmt-check clean distclean

apk:
	SLOT_BUILD_VARIANT=aot bash scripts/build-android.sh
	@echo "APK: $(APK)"

push: apk
	@if [ -n "$(SERIAL)" ]; then \
		$(ADB) $(ADB_ARGS) get-state >/dev/null 2>&1 || $(ADB) connect $(SERIAL); \
	fi
	$(ADB) $(ADB_ARGS) install -r $(APK)
	@echo "Installed $(APP_ID) on $(or $(SERIAL),device)"

run: push
	$(ADB) $(ADB_ARGS) shell am start -n $(APP_ID)/fyi.slot.konkr.MainActivity

logs:
	@$(ADB) $(ADB_ARGS) logcat -v time --pid=$$($(ADB) $(ADB_ARGS) shell pidof $(APP_ID))

# The Linux-only EGL tests live in the container; `container start` is a no-op
# when it is already running.
test:
	@container start $(CONTAINER) >/dev/null
	container exec -w $(CURDIR) $(CONTAINER) sh -c '\
		set -e; \
		cargo test --locked -p slot-android --lib; \
		cargo test --locked -p slot-android --features runtime-tests --lib; \
		cargo test --locked -p slot-achievements -p slot-retro -p slot-store -p slot-power; \
		cargo test --locked -p slot-gfx --no-default-features --test konkr'

test-one:
	@test -n "$(FILTER)" || { echo "usage: make test-one FILTER=name" >&2; exit 2; }
	@container start $(CONTAINER) >/dev/null
	container exec -w $(CURDIR) $(CONTAINER) \
		cargo test --locked -p slot-android --features runtime-tests --lib $(FILTER)

fmt:
	cargo fmt --all

fmt-check:
	cargo fmt --all -- --check

clean:
	rm -rf android/app/build android/build android/.gradle android/.kotlin
	rm -rf android/app/src/main/assets/apps_controls
	rm -rf target/*/incremental target/*/*/incremental
	@echo "Cleaned Gradle outputs, generated assets and Rust incremental caches"

distclean: clean
	rm -rf target
	rm -rf android/app/src/main/jniLibs
	rm -f android/local.properties
	@echo "Removed target/, prebuilt cores and local.properties"
