//! Focused cart fanart: the shelf's selected cart's RomM fanart as its
//! background, made ready off the GL thread like a wallpaper. The focused
//! cart and two on either side are kept decoded so stepping left or right
//! swaps the background at once, and the backdrop pans with the carousel.
//! Moving through the shelf with left/right fills that window as it goes. A
//! focused cart with no art keeps the shelf's wallpaper (or the theme's
//! ground).
use super::*;

/// How long a still shelf's focused cart must stay put before its fanart is
/// asked for: an untouched carousel doesn't request the cart on arrival, but
/// moving through the shelf fills the cache around the focus immediately.
const FANART_FOCUS_DELAY: Duration = Duration::from_millis(300);

/// Decoded fanarts kept: the focused cart and two on each side.
const FANART_CACHE: usize = 5;

/// Carts kept decoded on each side of the focused one.
const FANART_SIDE: i32 = 2;

/// Carts found to have no usable fanart this visit, kept briefly so they
/// aren't asked for again on every rest.
const FANART_MISSES: usize = 16;

/// Requests to Android (FocusedArtwork.kt): one JSON cart focus each.
pub(crate) static FOCUSED_ARTWORK_REQUEST: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// A shelf cart as its cart identity: the rack and the cart's ROM URI.
/// RomM-page carts keep `romm://<id>` until downloaded; a local cart is
/// matched by its system and file stem (no CRC is kept in the local index).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FocusKey {
    rack: usize,
    rom: String,
    platform: Platform,
    stem: String,
    romm_id: i64,
}

impl FocusKey {
    fn of(rack: usize, cart: &slot_store::Cart) -> Self {
        let rom = cart.rom.to_string_lossy().into_owned();
        let romm_id = rom.strip_prefix("romm://").and_then(|id| id.parse().ok()).unwrap_or(0);
        Self { rack, rom, platform: cart.platform, stem: cart.stem.clone(), romm_id }
    }

    /// Whether RomM can have art for this cart: Android games and Splore
    /// have none, and nor does a cart with no name to match.
    fn wants_art(&self) -> bool {
        self.romm_id > 0
            || (self.platform != Platform::Android
                && !self.stem.trim().is_empty()
                && !self.rom.starts_with("slot://")
                && !self.rom.starts_with("android-app:"))
    }
}

/// The fanart request as Android reads it.
fn fanart_request(token: u64, key: &FocusKey) -> String {
    serde_json::json!({
        "token": token,
        "platform": key.platform.dir_name(),
        "stem": key.stem,
        "rommId": key.romm_id,
    }).to_string()
}

struct Art {
    key: FocusKey,
    tex: slot_gfx::TexId,
    used: u64,
}

#[derive(Default)]
pub(super) struct Fanart {
    focus: Option<FocusKey>,
    focus_since: Option<Instant>,
    next_token: u64,
    /// Waiting for Android to resolve and fetch one cart's PNG.
    pending: Option<(u64, FocusKey)>,
    /// The PNG is being decoded and cropped off the GL thread.
    decoding: Option<(u64, FocusKey)>,
    decode_rx: Option<std::sync::mpsc::Receiver<(u64, FocusKey, Option<Vec<u8>>)>>,
    /// Decoded fanarts for the focused cart and its neighbours.
    entries: Vec<Art>,
    cache_tick: u64,
    /// The decoded cart whose fanart is drawn as the backdrop now; it stays
    /// while the next cart's art is still loading.
    shown: Option<FocusKey>,
    /// The shelf scroll position that cart was centred on: the backdrop's
    /// parallax anchor.
    shown_anchor: f32,
    /// A cart Android found no usable fanart for this visit: keep the
    /// wallpaper while it stays focused.
    missed: Vec<FocusKey>,
}

impl Engine {
    /// The carousel is showing its shelf at rest, with no menu, grid,
    /// Cart Studio, picker, game or insertion over it. Fanart is a carousel
    /// background only: elsewhere the shelf's wallpaper stays.
    fn carousel_fanart_scene(&self) -> bool {
        self.game.is_none() && !self.inserted && self.progress == 0.0
            && matches!(self.overlay, ShelfOverlay::None)
            && self.picker.is_none() && self.collection_picker.is_none()
            && self.collection_edit.is_none()
            && self.share_in.is_none() && self.share_out.is_none()
            && self.studio_flight.is_none() && self.group_slide.is_none()
            && self.lid_t == 0.0 && !self.lid_covered
            && !self.external_pending && !self.exiting_screen
            && self.eject_hold_remaining <= 0.0
            && self.label_scene.is_none() && self.polaroids.is_none()
            && !self.shelves_grid.animating()
    }

    fn focused_cart_key(&self) -> Option<FocusKey> {
        let shelf = self.shelves.get(self.active)?;
        let cart = shelf.carts.get(shelf.index)?;
        Some(FocusKey::of(self.active, cart))
    }

    /// The carts beside the focused one, in the order fanart would fill
    /// them: the way the shelf is going first so a quick run has its next
    /// carts ready before the ones already behind it.
    fn push_fanart_neighbours(&self, out: &mut Vec<FocusKey>) {
        let Some(shelf) = self.shelves.get(self.active) else { return };
        let way = if shelf.heading() < 0 { -1 } else { 1 };
        for dir in [way, -way] {
            for distance in 1..=FANART_SIDE {
                let Some(i) = shelf.cart_at_offset(dir * distance) else { continue };
                if i == shelf.index { continue; }
                let Some(cart) = shelf.carts.get(i) else { continue };
                let key = FocusKey::of(self.active, cart);
                if !out.contains(&key) { out.push(key); }
            }
        }
    }

    /// The cart's fanart window on the active shelf: focused and two on
    /// each side.
    fn fanart_window_keys(&self) -> Vec<FocusKey> {
        let Some(shelf) = self.shelves.get(self.active) else { return Vec::new() };
        let mut out = Vec::new();
        for off in -FANART_SIDE..=FANART_SIDE {
            let Some(i) = shelf.cart_at_offset(off) else { continue };
            let Some(cart) = shelf.carts.get(i) else { continue };
            let key = FocusKey::of(self.active, cart);
            if !out.contains(&key) { out.push(key); }
        }
        out
    }

    /// Whether a cart is still focused or inside the fanart window: a late
    /// fetch for any other cart can be dropped.
    fn fanart_cares(&self, key: &FocusKey) -> bool {
        if self.fanart.focus.as_ref() == Some(key) { return true; }
        if key.rack != self.active { return false; }
        self.fanart_window_keys().contains(key)
    }

    /// Pick the backdrop to draw: the focused cart's decoded art when it is
    /// ready, keeping the previous cart's art while the next is still
    /// loading; otherwise the wallpaper when the focused cart has no art.
    fn sync_fanart_shown(&mut self, focus_changed: bool) {
        let Some(focus) = self.fanart.focus.clone() else {
            self.fanart.shown = None;
            return;
        };
        if focus.rack != self.active {
            self.fanart.shown = None;
            return;
        }
        if self.fanart.entries.iter().any(|art| art.key == focus) {
            if focus_changed || self.fanart.shown.as_ref() != Some(&focus) {
                self.fanart.shown = Some(focus);
                if let Some(shelf) = self.shelves.get(self.active) {
                    self.fanart.shown_anchor = shelf.scroll_target();
                }
            }
            return;
        }
        if !focus.wants_art() || self.fanart.missed.contains(&focus) {
            self.fanart.shown = None;
            return;
        }
        // The next cart's art isn't decoded yet: keep the previous image on
        // screen instead of flashing the wallpaper while the carousel moves.
        let keep = self.fanart.shown.as_ref().is_some_and(|shown|
            shown.rack == self.active
                && self.fanart.entries.iter().any(|art| &art.key == shown));
        if !keep { self.fanart.shown = None; }
    }

    fn note_fanart_miss(&mut self, key: FocusKey) {
        if !self.fanart.missed.contains(&key) {
            if self.fanart.missed.len() >= FANART_MISSES { self.fanart.missed.remove(0); }
            self.fanart.missed.push(key);
        }
    }

    fn request_fanart(&mut self, key: FocusKey) {
        self.fanart.next_token = self.fanart.next_token.wrapping_add(1).max(1);
        let token = self.fanart.next_token;
        let request = fanart_request(token, &key);
        FOCUSED_ARTWORK_REQUEST.lock().unwrap_or_else(|e| e.into_inner()).push_back(request);
        self.fanart.pending = Some((token, key));
    }

    /// Upload a decoded fanart into the small cache, reusing its texture.
    fn store_fanart(&mut self, key: FocusKey, w: u32, h: u32, rgba: &[u8]) {
        let tick = self.fanart.cache_tick.wrapping_add(1).max(1);
        self.fanart.cache_tick = tick;
        self.fanart.missed.retain(|k| k != &key);
        if let Some(i) = self.fanart.entries.iter().position(|art| art.key == key) {
            let tex = self.fanart.entries[i].tex;
            self.gpu.update_texture(tex, w, h, rgba);
            self.fanart.entries[i].used = tick;
            self.gpu.pack_static_recovery(tex);
            return;
        }
        let tex = if self.fanart.entries.len() < FANART_CACHE {
            self.gpu.create_texture(w, h, rgba)
        } else {
            let shown = self.fanart.shown.clone();
            let focus = self.fanart.focus.clone();
            let window = self.fanart_window_keys();
            // Evict carts outside the focused window first, then the
            // least recently used; never the focused or shown image.
            let victim = self.fanart.entries.iter().enumerate()
                .filter(|(_, art)| Some(&art.key) != shown.as_ref() && Some(&art.key) != focus.as_ref())
                .min_by_key(|(_, art)| (window.contains(&art.key), art.used))
                .map(|(i, _)| i)
                .or_else(|| self.fanart.entries.iter().enumerate()
                    .filter(|(_, art)| Some(&art.key) != shown.as_ref())
                    .min_by_key(|(_, art)| (Some(&art.key) == focus.as_ref(), art.used))
                    .map(|(i, _)| i))
                .unwrap_or(0);
            let old = self.fanart.entries.swap_remove(victim);
            self.gpu.update_texture(old.tex, w, h, rgba);
            old.tex
        };
        self.gpu.pack_static_recovery(tex);
        self.fanart.entries.push(Art { key, tex, used: tick });
    }

    /// Track the focused cart, prefetch its neighbours at rest, and ask
    /// Android once for the focused cart's fanart. Runs before drawing.
    pub(super) fn prepare_fanart(&mut self) {
        let current = self.focused_cart_key();
        let focus_changed = self.fanart.focus != current;
        if focus_changed {
            self.fanart.focus = current.clone();
            self.fanart.focus_since = current.as_ref().map(|_| Instant::now());
        }
        self.sync_fanart_shown(focus_changed);
        let Some(key) = current else {
            self.fanart.pending = None;
            self.fanart.decoding = None;
            self.fanart.decode_rx = None;
            return;
        };
        let scene = self.carousel_fanart_scene();
        let delay_over = self.fanart.focus_since
            .is_none_or(|at| at.elapsed() >= FANART_FOCUS_DELAY);
        let moving = self.shelves.get(self.active)
            .is_some_and(|shelf| shelf.heading() != 0 || shelf.is_scrolling());
        let mut desired = vec![key.clone()];
        // While the shelf is moving (left/right through the carts), fill the
        // five-cart window as it goes instead of waiting for it to rest.
        if scene && (delay_over || moving) {
            self.push_fanart_neighbours(&mut desired);
        }
        if self.fanart.pending.as_ref().is_some_and(|(_, k)| !desired.contains(k)) {
            self.fanart.pending = None;
        }
        if self.fanart.decoding.as_ref().is_some_and(|(_, k)| !desired.contains(k)) {
            self.fanart.decoding = None;
            self.fanart.decode_rx = None;
        }
        if !scene || (!delay_over && !moving) || self.fanart.pending.is_some()
            || self.fanart.decoding.is_some() || self.fanart.decode_rx.is_some() {
            return;
        }
        let Some(candidate) = desired.into_iter().find(|k|
            k.wants_art()
                && !self.fanart.entries.iter().any(|art| art.key == *k)
                && !self.fanart.missed.contains(k)) else { return };
        self.request_fanart(candidate);
    }

    /// Android resolved and fetched one cart's fanart: decode and crop it
    /// off the GL thread. A stale token is dropped.
    pub(super) fn focused_artwork(&mut self, token: u64, path: String) {
        let matches = self.fanart.pending.as_ref().is_some_and(|(pending, _)| *pending == token);
        if !matches { return; }
        let Some((_, key)) = self.fanart.pending.take() else { return };
        if !self.fanart_cares(&key) { return; }
        if path.trim().is_empty() {
            self.note_fanart_miss(key);
            self.sync_fanart_shown(false);
            return;
        }
        let path = PathBuf::from(path);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let decoding_key = key.clone();
        let spawned = std::thread::Builder::new().name("slot-cart-fanart".into()).spawn(move || {
            let rgba = slot_ui::fanart_face_native(&path);
            let _ = tx.send((token, decoding_key, rgba));
        });
        match spawned {
            Ok(_) => {
                self.fanart.decode_rx = Some(rx);
                self.fanart.decoding = Some((token, key));
            }
            Err(error) => {
                crate::log_warn(&format!("focused fanart worker failed: {error}"));
                self.note_fanart_miss(key);
                self.sync_fanart_shown(false);
            }
        }
    }

    /// Upload at most one decoded fanart per frame, into its cache slot.
    pub(super) fn poll_fanart(&mut self) {
        let Some(rx) = self.fanart.decode_rx.as_ref() else { return };
        let made = match rx.try_recv() {
            Ok(made) => made,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.fanart.decode_rx = None;
                let failed = self.fanart.decoding.take().map(|(_, key)| key);
                if let Some(key) = failed {
                    if self.fanart_cares(&key) {
                        self.note_fanart_miss(key);
                        self.sync_fanart_shown(false);
                    }
                }
                return;
            }
        };
        self.fanart.decode_rx = None;
        let Some((decoding_token, key)) = self.fanart.decoding.take() else { return };
        if decoding_token != made.0 || key != made.1 { return; }
        if !self.fanart_cares(&key) { return; }
        let Some(rgba) = made.2 else {
            self.note_fanart_miss(key);
            self.sync_fanart_shown(false);
            return;
        };
        let (w, h) = (slot_ui::fanart_tex_w(), slot_ui::native_h());
        if rgba.len() != (w as usize * h as usize * 4) {
            self.note_fanart_miss(key);
            self.sync_fanart_shown(false);
            return;
        }
        crate::frame_watch::did(crate::frame_watch::WORK_WALLPAPER);
        self.store_fanart(key, w, h, &rgba);
        self.sync_fanart_shown(false);
    }

    /// The focused cart has a fanart background on screen now.
    pub(super) fn fanart_shown(&self) -> bool {
        self.carousel_fanart_scene()
            && self.fanart.focus.is_some()
            && self.fanart.shown.as_ref().is_some_and(|shown|
                shown.rack == self.active
                    && self.fanart.entries.iter().any(|art| &art.key == shown))
    }

    /// The focused cart's full-screen fanart, when it is shown.
    pub(super) fn fanart_texture(&self) -> Option<slot_gfx::TexId> {
        if !self.fanart_shown() { return None; }
        let shown = self.fanart.shown.as_ref()?;
        self.fanart.entries.iter().find(|art| &art.key == shown).map(|art| art.tex)
    }

    /// How far the fanart backdrop pans with the carousel right now.
    pub(super) fn fanart_shift(&self) -> f32 {
        if !self.fanart_shown() { return 0.0; }
        let Some(shown) = self.fanart.shown.as_ref() else { return 0.0 };
        if shown.rack != self.active { return 0.0; }
        self.shelves.get(self.active)
            .map_or(0.0, |shelf| shelf.backdrop_shift(self.fanart.shown_anchor))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cart(platform: Platform, stem: &str, rom: &str) -> slot_store::Cart {
        slot_store::Cart {
            platform, stem: stem.into(), title: stem.into(), code: String::new(),
            rom: PathBuf::from(rom), label: None, shell: None, battery: false,
        }
    }

    #[test]
    fn a_fanart_request_names_the_system_and_file_stem() {
        let key = FocusKey::of(3, &cart(Platform::Gba, "Pokemon Emerald", "content://roms/emerald.gba"));
        let json: serde_json::Value = serde_json::from_str(&fanart_request(7, &key)).unwrap();
        assert_eq!(json["token"], 7);
        assert_eq!(json["platform"], "GBA");
        assert_eq!(json["stem"], "Pokemon Emerald");
        assert_eq!(json["rommId"], 0);
    }

    #[test]
    fn a_romm_cart_keeps_its_server_id_for_its_fanart() {
        let key = FocusKey::of(2, &cart(Platform::Gb, "Tetris", "romm://42"));
        assert_eq!(key.romm_id, 42);
        let json: serde_json::Value = serde_json::from_str(&fanart_request(1, &key)).unwrap();
        assert_eq!(json["rommId"], 42);
        assert!(key.wants_art());
    }

    #[test]
    fn android_games_and_splore_have_no_romm_fanart() {
        assert!(!FocusKey::of(0, &cart(Platform::Android, "Gmail", "android-app:com.google.android.gm")).wants_art());
        assert!(!FocusKey::of(0, &cart(Platform::Pico8, "Splore", "slot://pico8/Splore.p8")).wants_art());
        assert!(!FocusKey::of(0, &cart(Platform::Gba, "", "content://roms/x.gba")).wants_art());
    }

    #[test]
    fn different_racks_with_the_same_cart_are_distinct_fanart_focuses() {
        let same = "content://roms/emerald.gba";
        assert_ne!(
            FocusKey::of(0, &cart(Platform::Gba, "Pokemon Emerald", same)),
            FocusKey::of(17, &cart(Platform::Gba, "Pokemon Emerald", same)),
        );
    }
}

#[cfg(all(test, target_os = "linux"))]
mod render_tests {
    use super::*;
    use crate::library::RomEntry;

    fn entries() -> Vec<RomEntry> {
        let json = r#"[
            {"title":"Game One","platform":"GBA","uri":"content://roms/game-one.gba"},
            {"title":"Game Two","platform":"GBA","uri":"content://roms/game-two.gba"}
        ]"#;
        serde_json::from_str(json).unwrap()
    }

    fn many_entries(count: usize) -> Vec<RomEntry> {
        (0..count).map(|i| serde_json::from_value(serde_json::json!({
            "title": format!("Game {i}"),
            "platform": "GBA",
            "uri": format!("content://roms/game-{i}.gba"),
        })).unwrap()).collect()
    }

    fn write_png(path: &Path, colour: [u8; 4]) {
        let file = std::fs::File::create(path).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 8, 8);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let pixels: Vec<u8> = colour.iter().copied().cycle().take(8 * 8 * 4).collect();
        writer.write_image_data(&pixels).unwrap();
    }

    fn settle_focus(engine: &mut Engine) {
        engine.fanart.focus_since = Some(Instant::now() - FANART_FOCUS_DELAY - Duration::from_millis(1));
        engine.prepare_fanart();
    }

    fn next_request(engine: &mut Engine) -> u64 {
        engine.prepare_fanart();
        settle_focus(engine);
        engine.fanart.pending.as_ref().map(|(token, _)| *token).expect("fanart request")
    }

    fn finish_decode(engine: &mut Engine) {
        for _ in 0..300 {
            engine.poll_fanart();
            if engine.fanart.decoding.is_none() && engine.fanart.decode_rx.is_none() { return; }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("fanart decode did not finish");
    }

    fn load_fanart(engine: &mut Engine, token: u64, path: &str) {
        engine.focused_artwork(token, path.into());
        finish_decode(engine);
    }

    fn corner(engine: &mut Engine) -> [u8; 3] {
        for _ in 0..4 { engine.draw(0, || {}); }
        let rgba = engine.gpu.read_frame();
        let at = ((OUT_H as usize / 2) * out_w() as usize + 4) * 4;
        [rgba[at], rgba[at + 1], rgba[at + 2]]
    }

    #[test]
    fn the_focused_carts_fanart_shows_as_the_carousel_background() {
        let _surface = slot_gfx::TestEgl::new();
        let mut engine = Engine::new(1, Some(&entries())).unwrap();
        engine.settings.wallpaper = crate::settings::WallpaperPick::None;
        engine.reload_wallpaper(None);
        let token = next_request(&mut engine);
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("fanart.png");
        write_png(&png, [240, 20, 20, 255]);
        load_fanart(&mut engine, token, png.to_string_lossy().as_ref());
        assert!(engine.fanart_shown());
        let rgb = corner(&mut engine);
        assert!(rgb[0] > 70 && rgb[0] > rgb[1] + 40 && rgb[0] > rgb[2] + 40, "{rgb:?}");
    }

    #[test]
    fn a_focused_cart_without_fanart_keeps_the_carousels_wallpaper() {
        let _surface = slot_gfx::TestEgl::new();
        let mut engine = Engine::new(1, Some(&entries())).unwrap();
        engine.settings.wallpaper = crate::settings::WallpaperPick::None;
        engine.reload_wallpaper(None);
        let token = next_request(&mut engine);
        engine.focused_artwork(token, String::new());
        assert!(!engine.fanart_shown());
        let expected = menu_style::shelf_ground();
        let rgb = corner(&mut engine);
        for i in 0..3 {
            assert_eq!(rgb[i], (expected[i] * 255.0).round() as u8, "{rgb:?}");
        }
    }

    #[test]
    fn menus_grid_cart_studio_and_inserted_carts_keep_the_wallpaper() {
        let _surface = slot_gfx::TestEgl::new();
        let mut engine = Engine::new(1, Some(&entries())).unwrap();
        let token = next_request(&mut engine);
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("fanart.png");
        write_png(&png, [20, 200, 20, 255]);
        load_fanart(&mut engine, token, png.to_string_lossy().as_ref());
        assert!(engine.fanart_texture().is_some());
        for overlay in [ShelfOverlay::Menu { row: 0 }, ShelfOverlay::Shelves { rack: 0 },
                        ShelfOverlay::CartStudio, ShelfOverlay::Settings { row: 0 }] {
            engine.overlay = overlay;
            assert!(engine.fanart_texture().is_none(), "{overlay:?}");
        }
        engine.overlay = ShelfOverlay::None;
        assert!(engine.fanart_texture().is_some());
        engine.inserted = true;
        assert!(engine.fanart_texture().is_none());
        engine.inserted = false;
        engine.progress = 0.4;
        assert!(engine.fanart_texture().is_none());
        engine.progress = 0.0;
        assert!(engine.fanart_texture().is_some());
    }

    #[test]
    fn a_stale_fanart_result_does_not_cover_the_new_focused_cart() {
        let _surface = slot_gfx::TestEgl::new();
        let mut engine = Engine::new(1, Some(&entries())).unwrap();
        let token = next_request(&mut engine);
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("fanart.png");
        write_png(&png, [240, 20, 20, 255]);
        // The focus moves on before the old cart's fanart came back.
        engine.shelves[engine.active].select(1);
        engine.prepare_fanart();
        engine.focused_artwork(token, png.to_string_lossy().into_owned());
        engine.poll_fanart();
        assert!(engine.fanart.shown.is_none());
        assert!(!engine.fanart_shown());
        assert!(engine.fanart_texture().is_none());
    }

    #[test]
    fn the_previous_fanart_stays_while_the_next_cart_loads() {
        let _surface = slot_gfx::TestEgl::new();
        let mut engine = Engine::new(1, Some(&entries())).unwrap();
        engine.settings.wallpaper = crate::settings::WallpaperPick::None;
        engine.reload_wallpaper(None);
        let token = next_request(&mut engine);
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("fanart.png");
        write_png(&png, [240, 20, 20, 255]);
        load_fanart(&mut engine, token, png.to_string_lossy().as_ref());
        assert!(engine.fanart_shown());

        // Moving to the next cart whose art isn't ready yet keeps the old
        // image instead of flashing the wallpaper/default for the animation.
        engine.shelves[engine.active].go_by(1);
        engine.prepare_fanart();
        assert!(engine.shelves[engine.active].is_scrolling());
        assert!(engine.fanart_shown());
        let rgb = corner(&mut engine);
        assert!(rgb[0] > 70 && rgb[0] > rgb[1] + 40 && rgb[0] > rgb[2] + 40, "{rgb:?}");
    }

    #[test]
    fn a_ready_neighbours_fanart_swaps_immediately_and_moves_with_the_carousel() {
        let _surface = slot_gfx::TestEgl::new();
        let mut engine = Engine::new(1, Some(&entries())).unwrap();
        engine.settings.wallpaper = crate::settings::WallpaperPick::None;
        engine.reload_wallpaper(None);
        let token = next_request(&mut engine);
        let dir = tempfile::tempdir().unwrap();
        let red = dir.path().join("red.png");
        write_png(&red, [240, 20, 20, 255]);
        load_fanart(&mut engine, token, red.to_string_lossy().as_ref());
        assert!(engine.fanart_shown());

        // Resting on the first cart prefetches the neighbour's fanart.
        engine.fanart.focus_since = Some(Instant::now() - FANART_FOCUS_DELAY - Duration::from_millis(1));
        engine.prepare_fanart();
        let prefetch = engine.fanart.pending.as_ref().map(|(token, _)| *token)
            .expect("neighbour prefetch");
        let green = dir.path().join("green.png");
        write_png(&green, [20, 220, 20, 255]);
        load_fanart(&mut engine, prefetch, green.to_string_lossy().as_ref());
        let rgb = corner(&mut engine);
        assert!(rgb[0] > rgb[1] + 40, "the focused cart stays red while prefetching: {rgb:?}");

        // Stepping to the neighbour swaps the already decoded art at once,
        // before the carousel spring has even moved.
        engine.shelves[engine.active].go_by(1);
        engine.prepare_fanart();
        assert!(engine.shelves[engine.active].is_scrolling());
        assert!(engine.fanart_shown());
        assert!(engine.fanart_shift() > 0.0, "the backdrop starts ahead of the next cart");
        let rgb = corner(&mut engine);
        assert!(rgb[1] > 70 && rgb[1] > rgb[0] + 40 && rgb[1] > rgb[2] + 40, "{rgb:?}");
        for _ in 0..180 { engine.shelves[engine.active].update(1.0 / 60.0); }
        assert!(engine.fanart_shift().abs() < 0.5, "the backdrop settles with the cart");
    }

    fn load_next_fanart(engine: &mut Engine, dir: &Path, colour: [u8; 4]) {
        let token = next_request(engine);
        let png = dir.join(format!("fanart-{token}.png"));
        write_png(&png, colour);
        load_fanart(engine, token, png.to_string_lossy().as_ref());
    }

    fn assert_cache_is_window(engine: &Engine) {
        let window = engine.fanart_window_keys();
        let entries: Vec<_> = engine.fanart.entries.iter().map(|art| art.key.clone()).collect();
        assert_eq!(entries.len(), FANART_CACHE);
        assert_eq!(window.len(), FANART_CACHE);
        for key in &window {
            assert!(entries.contains(key), "missing {key:?} from {entries:?}");
        }
        for key in &entries {
            assert!(window.contains(key), "stale {key:?} beside {window:?}");
        }
    }

    #[test]
    fn the_carousel_keeps_the_focused_cart_and_two_fanarts_on_each_side() {
        let _surface = slot_gfx::TestEgl::new();
        let mut engine = Engine::new(1, Some(&many_entries(8))).unwrap();
        engine.settings.wallpaper = crate::settings::WallpaperPick::None;
        engine.reload_wallpaper(None);
        let dir = tempfile::tempdir().unwrap();
        for i in 0..FANART_CACHE {
            load_next_fanart(&mut engine, dir.path(), [240, 20 + i as u8 * 20, 20, 255]);
        }
        assert_cache_is_window(&engine);
    }

    #[test]
    fn moving_quickly_through_carts_keeps_the_five_fanart_window_populated() {
        let _surface = slot_gfx::TestEgl::new();
        let mut engine = Engine::new(1, Some(&many_entries(8))).unwrap();
        engine.settings.wallpaper = crate::settings::WallpaperPick::None;
        engine.reload_wallpaper(None);
        let dir = tempfile::tempdir().unwrap();
        for i in 0..FANART_CACHE {
            load_next_fanart(&mut engine, dir.path(), [240, 20 + i as u8 * 20, 20, 255]);
        }
        assert_cache_is_window(&engine);

        // Two quick right presses before the focus delay has passed and while
        // the shelf is still moving: each brings in a new far-right image.
        for (step, expected) in [(1usize, 3usize), (2, 4)] {
            engine.shelves[engine.active].go_by(1);
            engine.fanart.focus_since = Some(Instant::now());
            engine.prepare_fanart();
            assert!(engine.shelves[engine.active].is_scrolling());
            let wanted = FocusKey::of(engine.active,
                &engine.shelves[engine.active].carts[expected]);
            let pending = engine.fanart.pending.as_ref().map(|(_, key)| key.clone())
                .expect("prefetch while moving");
            assert_eq!(pending, wanted, "step {step}");
            let token = engine.fanart.pending.as_ref().unwrap().0;
            let png = dir.path().join(format!("moving-{step}.png"));
            write_png(&png, [20, 40 + step as u8 * 80, 230, 255]);
            load_fanart(&mut engine, token, png.to_string_lossy().as_ref());
            assert_cache_is_window(&engine);
        }
        assert!(engine.fanart_shown());
        assert!(engine.fanart_texture().is_some());
    }
}
