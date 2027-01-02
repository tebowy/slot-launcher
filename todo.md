# Local soft fork: tracking hub

Feasibility notes and progress for planned changes.

## 1. Fetch fanart for particular titles from RomM

**Feasible, medium work.**

- RomM client currently fetches ROM lists, downloads, saves, states, firmware,
  and labels from slot.'s own art set; artwork is not fetched or stored.
  - `Romm.Game` has no artwork fields (`android/app/src/main/java/fyi/slot/konkr/Romm.kt:62`).
  - `readGame` ignores media fields/endpoints (`RommGames.kt`).
  - `RommEntry` passed to Rust has no artwork path (`crates/slot-android/src/runtime/romm.rs:43`).
- Existing label pipeline is a good template: private PNG cache (`RommLabels.kt:17`),
  worker-thread fetch (`RommPage.kt:464`), Rust notification (`bridge/romm_server.rs`).
- Main uncertainty: exact RomM artwork API/fields vary by RomM version (3.x/4.x/5.x).
  Confirm whether the target server exposes artwork through the `/api/roms` response
  or per-ROM media/assets endpoints. Check viewer scope: `READ_SCOPES` omits
  `assets.read` (`Romm.kt:47-49`); full accounts include it.
- Practical design: lazily fetch/cache only focused/prefetched titles rather than the
  whole library; reuse `authorizedRaw` (`Romm.kt:480`) and the label cache directory.
- Confirmed: 4.x/5.x detail responses carry ScreenScraper `fanart_path` (5.x also
  ES-DE gamelist `fanart_path`); 3.x has only `merged_screenshots`. Fanart is served
  from `/assets/romm/resources/...` without `assets.read`; screenshot fallbacks may
  be `/api/raw/assets/...`, which viewer tokens cannot read.
- Implemented: `RommArtwork.kt` caches PNGs in the label cache directory;
  browsing the RomM grid fetches no fanart, downloading picked carts starts
  their fanart fetch, and `FocusedArtwork.kt` fetches the focused shelf cart's
  art.

- [x] Confirm RomM artwork API surface for target server versions
- [x] Add artwork cache and per-game fetch worker on Kotlin side
- [x] Add focused-cart artwork request/result bridge into Rust
- [x] Add unit tests for parser/cache/fetch behavior

## 2. Show focused-cart fanart as the carousel background

**Feasible, mostly plumbing + rendering.**

- `Engine::draw` paints ground/wallpaper before the shelf (`runtime.rs:3769-3774`)
  via `slot_ui::draw_ground_tinted` (`slot-ui/src/backdrop.rs:78`);
  `draw_backdrop` with a scrim already exists (`backdrop.rs:94`). Fanart can be a
  full-screen texture inserted between ground and shelf draw.
- Wallpaper pipeline is a ready pattern: decode off GL thread, receive via `mpsc`,
  upload one texture per frame (`runtime/wallpaper_ui.rs:64`, `:162`, `:188`);
  `slot_ui::wallpaper_face_native` cover-crops any PNG to native panel size.
- Focus tracking: `shelf.index` is the selected cart; `prepare_visible`/carousel code
  runs every frame and tracks `last_cart_navigation`. Key requests/results by
  rack + cart identity so stale workers cannot replace newer focus.
- Matching wrinkle: RomM-page carts have `romm://<id>` (`romm.rs:259`), but ordinary
  shelf carts lose the RomM ID after download. Local library metadata has no CRC
  (`crates/slot-android/src/library.rs:14`), so matching is platform + filename/stem;
  `Romm.romIdFor` (`RommAssets.kt`) performs exact-name lookup with server-search
  fallback. Cache result and fall back to wallpaper when signed out or not found.
- Risks: keep decode/upload off GL thread; one or small LRU of native-size textures;
  decide behavior on menus/grid/Cart Studio/inserted carts and layering with
  wallpaper tint/scrim/`Wallpaper None`.

- Implemented: `runtime/fanart.rs` tracks the focused cart by rack and ROM
  identity, asks after 300 ms at rest, decodes off the GL thread and keeps the
  focused cart and two carts on each side in a five-texture cache while moving
  with left/right, drawn in place of the wallpaper with `draw_backdrop`'s 0.62
  scrim and a parallax pan that follows the carousel. Left/right swaps at once
  for ready neighbours; while
  the next cart's art is still loading the previous image stays, so no
  wallpaper flash during the animation. Only the settled carousel shows it;
  menus, Shelves grid, Cart Studio, pickers, share scenes, transitions, the
  closed lid and inserted/game states keep the wallpaper (or theme ground for
  `Wallpaper None`). Over fanart the shelf/status ink is white.
  `FocusedArtwork.kt` coalesces requests and uses `Romm.focusedRomId` (cached
  platform + stored file stem lookup) then the existing `fetchArtwork` cache;
  signed out, missing art or failures fall back to wallpaper. Stale
  tokens/callbacks are dropped.
- [x] Add focused-cart background state + worker decode/upload
- [x] Add request/callback between Rust focus and Kotlin artwork cache
- [x] Resolve local shelf carts to RomM entries (platform + name)
- [x] Decide fallback/layering rules and add rendering tests

## 3. Reset button in the in-ROM pause menu

**Feasible, small-to-medium work.**

- Menu is action-based: add `PauseRow::Reset` (`runtime.rs:4127`), include/exclude it
  in row sets (`runtime.rs:4218`), map label in `pause_row_text` (`:4226`), handle it
  in `key_game_menu` (`keys.rs:364`), draw via generic menu (`menu_draw.rs:914`).
- `MENU_TEXT` is a fixed 203-entry array and indices are used everywhere
  (`runtime.rs:702`); append label at end, never insert. Reset makes solo Game Menu
  7 rows; existing scrolling `draw_menu_rows` supports it (`menu_look.rs:81`).
- Reset needs `retro_reset` in libretro wrapper:
  - `slot-retro/src/ffi.rs:218-273` loads `retro_cheat_reset` but not `retro_reset`.
  - Add `RetroCore` trait method (`slot-retro/src/core.rs:103`), implement in
    `LibretroCore` (`libretro.rs:1311`), forward through RA `Tracked` wrapper
    (`slot-achievements/src/core.rs:84`).
- Add `GameSession::reset` (`game.rs:386`) and invalidate speculative state:
  run-ahead snapshots/flags, preemptive states, rewind history, frame blending,
  pending undo, audio/input timing helpers. Decide whether Reset closes the menu;
  closing to `ShelfOverlay::None` avoids needing `redraw_paused_game`.
- Hide Reset during Link and `requires_relaunch` sessions (like States/Cheats/Settings)
  to avoid desync. Update exact row-array/hint tests (`ui_feedback_tests.rs`,
  `settings_pages_tests.rs`). Core reset preserves battery SRAM in memory, so a later
  Save & Eject still writes it.

- Implemented: libretro `retro_reset` is loaded in `ffi.rs`, exposed as
  `RetroCore::reset`, implemented by `LibretroCore`, forwarded by RA `Tracked` and
  `MockCore`. `GameSession::reset` refuses Multiplayer/relaunch and quarantined
  Run-Ahead sessions, clears Run-Ahead video/snapshots, Preemptive Frames, rewind
  history and pending undo, restarts the core, and re-applies active cheats; battery
  SRAM stays in memory. Solo Game Menu rows append `Reset Game` (`MENU_TEXT` 203)
  after Save & Eject; Link and relaunch rows omit it. Confirming Reset when it
  cannot run shows the error instead of closing. `Engine::reset_running_game` closes
  to `ShelfOverlay::None` and clears frame blending, timing controls, frame debt,
  resamplers and queued audio.
- [x] Expose `retro_reset` in FFI/trait/implements/wrappers
- [x] Add `GameSession::reset` state invalidation
- [x] Add `PauseRow::Reset` to rows, label, key handler and restrictions
- [x] Update/add menu and reset tests

## 4. Bezel overlays for GB/GBC at Integer scale on 1240x1080

**Feasible; existing infrastructure, new geometry/art needed.**

- Player-supplied `Overlays/` already support GB/GBC generically: scanning,
  viewport/transparent-hole detection, and `place_in_custom_overlay` are
  platform-agnostic (`custom_overlay.rs`, `game_options.rs:162`). On 1240x1080,
  `sizes_offered(Gb, panel)` is true because Integer and Original Ratio differ, so a
  matching-shape PNG with a hole (or `.cfg` viewport) already works.
- Built-in GB/GBC bezels are hidden on 1240x1080:
  - Geometry: 7x integer = 1120x1008 picture at (60, 36); side margins 60 px (4.8%),
    top/bottom 36 px (3.3%).
  - `bezel_has_room` requires 8% side margin (`video_mode.rs:561`), so
    `Bezel::Default` is hidden (asserted false at `video_mode.rs:951`).
  - `watomsk_fit` for GB/GBC checks only full-height Original Ratio rect (x=20), so
    returns `None` even in Integer mode (`video_mode.rs:714-720`, test `:973`);
    `builtin_bezel_offered` likewise false (`:789`, test `:1002`).
- Smallest code change: in GB/GBC branch of `watomsk_fit`, test active `mode` rect
  (Integer 1120x1008 has 60 px margin passing 4% `ROOM`), and decide whether 8% rule
  for `Bezel::Default` is lowered/special-cased. Existing nearest-shape Watomsk asset
  (4:3) can be squeezed into 60 px side bars by `fit_overlay` (`fit_overlay.rs:53`),
  though logos become noticeably smaller.
- Better visual result: add dedicated GB/GBC `own_overlay` design for narrow integer
  bars, or new Watomsk exports for 1240x1080 shape (`tools/watomsk-overlays/export.py`
  currently emits only 3:2, 4:3, 16:9). `own_overlay::MIN_BAR` is 8%
  (`slot-ui/src/own_overlay.rs:88`), so policy would need adjusting for these bars.
- Test updates: explicit 1240x1080 assertions in `video_mode.rs` (`:948-952`, `:973`,
  `:1002`); Settings row visibility follows automatically once `bezel_offered` is
  true. Settings keys already exist (`bezel_gb`/`bezel_gbc`, keys 27/26).

- [ ] Decide: built-in overlay vs document-only custom `Overlays/` (or both)
- [ ] Add/adjust geometry in `watomsk_fit` / `builtin_bezel_offered` / thresholds
- [ ] Create or adapt artwork for 1240x1080 (or narrow-bar own design)
- [ ] Update video_mode tests and overlay preview tests

## 5. Fetch gameplay videos from RomM and ES-DE-style screensaver

Idea parked here so it isn't forgotten.

- Similarly to background fanart fetching for on-shelf items, fetch a game's
  video from RomM when the game is added to the shelf (and/or lazily for the
  focused cart), cache it locally.
- Use those fetched videos for an ES-DE-like screensaver mode (attract/demo
  playback on the shelf).
- Open questions to investigate later: RomM video API/version support, video
  formats and Android playback pipeline (`MediaPlayer`/`ExoPlayer` vs native
  decoder), cache location and size limits, offline/invalid fallback, how
  screensaver mode is triggered and exited, and interaction with existing
  carousel/wallpaper/fanart background.

- [ ] Confirm RomM video endpoint and format on target server versions
- [ ] Decide fetch trigger (on add vs lazy focus) and cache policy
- [ ] Design playback layer and ES-DE-style screensaver behavior
- [ ] Add tests for video cache/fetch and screensaver state transitions

## 6. Lower-priority verification cleanup notes

- `cargo clippy --workspace --all-targets` has no errors, but warning-level
  lints worth cleaning:
  - `crates/slot-android/src/link/net.rs`: `suspicious_assignment_formatting`
    in tests (`game=*b"..."` missing spaces around `=`).
  - `crates/slot-android/src/organizer.rs:517`: `drop_non_drop`
    (`drop(apply)` on a closure).
  - `crates/slot-android/src/link/cable.rs:519-520` and
    `crates/slot-ui/src/pixel_bar.rs:529`: `assertions_on_constants`; use
    `const { assert!(...) }` or an allow to keep the compile-time invariant.
  - `crates/slot-android/src/ra_sync.rs:80,86,119,238`:
    `neg_cmp_op_on_partial_ord`; `!(x > 0.0)` intentionally rejects NaN, so
    keep with an allow or rewrite explicitly.
  - `crates/slot-ui/src/cartridge_shadow.rs:246`: `items_after_test_module`.
  - `crates/slot-ui/src/themes.rs:72` and
    `crates/slot-android/src/cart_share_net.rs:101`: `large_enum_variant`.
- Kotlin compilation has 32 warnings, mostly Android deprecations and
  always true/false conditions. `MainLinkNetwork.kt:39,50` still mixes a
  nullable `InetAddress.hostAddress` with non-null `String`; handle null or
  assert non-null.
- `FolderSyncTest.foldersNamedAlikeButForLetterCaseAreOneFolderOnACard`
  fails on case-insensitive macOS hosts; CI runs Linux, so ignored.
- `task fmt:check` fails on clean `main` with rustfmt 1.9.0 (layout-only
  differences, no semantic changes); run `cargo fmt --all` separately or
  relax the gate.

## 7. Drop the package rename and keep upstream identity on 3.4.0

This was the v3.4.0 fork setup; the 3.5.0 port is recorded in section 8.

- Drop `2f037ea7` ("Rename the app package to party.slot") and replay the rest
  of the local commits on the v3.4.0 base with `fyi.slot.konkr` paths and
  `Java_fyi_slot_konkr_*` JNI names.
- Release/non-diag stays upstream: `fyi.slot.konkr`, label `slot.`.
- The local `.diag` debug build keeps upstream's `applicationIdSuffix = ".diag"`
  (app id `fyi.slot.konkr.diag`) and gets the local label `slot-t` from a debug
  string resource overriding `slot_app_name`; the manifest uses that string.
- Omit the generated APK assets accidentally added by the fanart commit
  (`apps_controls/`, `licenses/`, `core-build-*.json` are made by the core
  build scripts and stay untracked).
- [x] Drop package rename and restore `fyi.slot.konkr` identity
- [x] Set `.diag` debug label to `slot-t`; keep release `slot.`
- [x] Replay remaining local commits on the v3.4.0 base
- [x] Verify identity, tests and Android build

## 8. Port to upstream 3.5.0

Done on branch `local-3.5.0`, based on tag `v3.5.0`, keeping upstream identity
(`fyi.slot.konkr`, JNI names and release label).

- Upstream 3.5.0 uses `android:label="${appLabel}"` with `slot.` / `slot. beta`
  in `build.gradle.kts`; the `.diag` debug build now sets `appLabel = "slot-t"`
  there instead of using a string resource.
- Reset Game reused upstream's `RetroCore::reset` / `retro_reset` (adding only
  audio clearing to `LibretroCore::reset`, the mock reset and the game session
  reset). Its menu row moved to the end (222).
- Pixel Bar was kept: `slot_edges` now follows upstream's async `start_pixels` /
  `later_pictures` startup, its menu labels moved to 223-226, its settings keys
  to 219-221, and its slot-edge test allows the Arcade bar's deeper dark base.
- Smart frame blending added `SMART` and `IN-CORE` value names before Cart
  Shadow, renumbering the derived constants and fixing the test core list.
- RA badge, fanart, RomM multi-file downloads and the RomM RA tag merged with
  upstream's 3.5.0 changes (`start_faces::Parts` face set, ArcadeSets,
  ZIP-original handling and RA fields).
- Dropped `67f95e7c` (battery test fix): upstream fixed the same
  `battery_writer.rs` temp-dir flake independently.
- [x] Rebase local commits onto upstream 3.5.0
- [x] Resolve 3.5.0 port conflicts and verify with tests and Android build

## 9. Local Linux test container

- Linux-only Rust tests (`--features runtime-tests`, EGL/Mesa, `slot-retro`'s
  `hw_render_gl`) run in the persistent Apple `container` `slot-tests`:
  Debian 13 trixie arm64, Rust 1.96, Mesa software EGL, Cargo target
  `/root/slot-target`, repo bind-mounted at the same absolute path.
- Start it with `container start slot-tests` and run tests with:

  ```sh
  container exec -w /Users/anon/src/agents/retroid/clones/slot-for-android \
    slot-tests cargo test --locked --features runtime-tests -p slot-android --lib
  ```

  See `AGENTS.md` for the recreation commands.
- OrbStack's arm64 `ubuntu` VM is retired. Keep its amd64 VM only for
  Rosetta 2 / x86_64-bound builds that cannot run natively on this Mac.
