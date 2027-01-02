# Notes for anyone changing this repository

These rules apply to everyone. Start with `docs/ARCHITECTURE.md` (where things are) and `docs/DEVELOPING.md` (how to build, test and release).

## Never change

Changing any of these would make a different app, or lose players' data:

- The app id `fyi.slot.konkr`, the Kotlin package `fyi.slot.konkr`, and the JNI names `Java_fyi_slot_konkr_*`.
- The names of the files on the handheld, for example `slot-konkr-settings.json`, `konkr-favorites.json` and `konkr-recents.json`.
- The signing key, and the `KONKR` model code on the sticker (`slot-ui/src/sticker.rs`).

## Commits and branches

- One commit per topic, with a title that says what changed for the player or the code.
- Commit messages, code, comments and docs are in English.
- Work on a branch and push the branch. Never push or merge to `main` yourself.
- Don't add tool attribution anywhere: commits, branch names, files, changelogs or release notes. That means no `Co-Authored-By` trailer, no session links and no "generated with" lines.
- Run `task test` (on Linux or in the Mac container below) and `task fmt:check` before pushing. The Android build must have no warnings.

## Releases

- Never publish a release or merge into `main` without the maintainer's explicit approval.
- The maintainer approves the release notes first.
- A beta branch (`beta/<version>`) is pushed only when the maintainer asks for it.

## What never goes in the repository

- Secrets and keys. They live in the repository's GitHub secrets.
- Games, BIOS files, and PICO-8 or Lexaloffle files.

## How the code is laid out

- The Rust engine is `Engine` (`crates/slot-android/src/runtime.rs`). Its methods are split by subject into `runtime/*.rs`, as `impl Engine` blocks.
- The game session `GameSession` (`game.rs`) is split the same way into `game/`.
- Keep that split: add a method to the file for its subject, or start a new file for a new subject.
- `MainActivity.kt` keeps the lifecycle. Each subject has a `Main<Subject>.kt` file of extension functions.
- A new JNI function needs both sides: a Kotlin `external fun` and a Rust `Java_fyi_slot_konkr_…` export. The bridge test fails when one side is missing.
- Colours that change with the theme go in the theme files (`crates/slot-ui/themes/`, see `docs/THEMES.md`), not in the code. Every theme must cover every shelf and console.
- Tests sit next to the code they test. Name a test after what the player sees.

## Building on this Mac

The repo is shared into a persistent Debian 13 (trixie) arm64 Apple
`container` named `slot-tests` at the same absolute path. It caches Rust 1.96,
the Cargo registry, the build target (`CARGO_TARGET_DIR=/root/slot-target`)
and Mesa. The container is stopped when unused; start it when needed:

```sh
container start slot-tests
```

If it is gone, recreate it:

```sh
container run -d --name slot-tests --cpus 8 --memory 8G \
  -e PATH=/root/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
  -e CARGO_TARGET_DIR=/root/slot-target \
  -v /Users/anon/src/agents/retroid/clones/slot-for-android:/Users/anon/src/agents/retroid/clones/slot-for-android \
  debian:stable-slim sleep infinity
container exec slot-tests sh -c 'export DEBIAN_FRONTEND=noninteractive; apt-get update && apt-get install -y build-essential curl ca-certificates libegl-dev libegl1 libegl-mesa0 libgl1-mesa-dri libgl-dev libgles-dev libgles2 mesa-libgallium libglx-mesa0 pkg-config python3'
container exec slot-tests sh -c 'curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain 1.96 --profile minimal -c rustfmt -c clippy'
```

- Run the Rust tests in the container; the EGL tests (`--features
  runtime-tests` and `slot-retro`'s `hw_render_gl`) are Linux-only and do not
  compile on Darwin. Mesa's software EGL works headless, with no
  `LIBGL_ALWAYS_SOFTWARE` needed; the runtime suite takes about 7 minutes.

  ```sh
  container exec -w /Users/anon/src/agents/retroid/clones/slot-for-android \
    slot-tests cargo test --locked -p slot-android --features runtime-tests --lib
  ```

- The non-EGL desktop tests still run natively on macOS (`cargo test --locked
  -p slot-android --lib`, `slot-ui`, `slot-achievements`, etc.). `cargo` on
  PATH is Homebrew's; the pinned 1.96 toolchain is in
  `~/.rustup/toolchains/1.96-aarch64-apple-darwin/bin`.
- OrbStack's arm64 `ubuntu` VM is retired. Keep OrbStack's amd64 VM only for
  Rosetta 2 / x86_64-bound builds that cannot run natively on this Mac.
- The debug APK builds natively on the Mac, with no Linux VM. The NDK's
  `darwin-x86_64` prebuilt toolchain runs under Rosetta. Set the toolchain, SDK
  and JDK first, then run the build script:

  ```sh
  export PATH="$HOME/.rustup/toolchains/1.96-aarch64-apple-darwin/bin:$HOME/.cargo/bin:$PATH"
  export ANDROID_HOME="$HOME/Library/Android/sdk"
  export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.2.12479018"
  export JAVA_HOME="/Library/Java/JavaVirtualMachines/temurin-17.jdk/Contents/Home"
  bash scripts/build-android.sh
  ```

  - JDK 17 is required: the default JDK 27 breaks the Android Gradle Plugin's `JdkImageTransform`.
  - Gradle is Homebrew's `gradle` (9.9.4, which works). The SDK needs `platforms;android-35`, `build-tools;35.0.0`, `ndk;27.2.12479018` and `platform-tools`; `cargo-ndk` is in `~/.cargo/bin`, and the Rust target is `aarch64-linux-android`.
  - The script skips cores that are already in `android/app/src/main/jniLibs/arm64-v8a`. A core rebuild uses the same NDK, but some core scripts hardcode the `linux-x86_64` toolchain path (for example `scripts/build-gpsp-android.sh`) and need that changed to `darwin-x86_64` first.
  - Output: `android/app/build/outputs/apk/debug/app-debug.apk` (about 92 MB, `libslot_android.so` and all 23 libretro cores).
- The debug APK is the `.diag` package (`fyi.slot.konkr.diag`) and is signed with the Mac's `~/.android/debug.keystore`. Keep that file backed up: losing it means `adb install -r` fails with a signature mismatch on a device that has the previous build.
