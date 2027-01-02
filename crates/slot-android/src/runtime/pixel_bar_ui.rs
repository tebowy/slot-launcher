//! Interface > Status Bar > Pixel: the LED-matrix bar's engine side.
use super::*;

impl Engine {
    /// A first run shows its sentence alone: nothing above it until the first
    /// scan starts (Siham 2026-11-09).
    pub(super) fn shelf_first_run(&self) -> bool {
        self.shelf_status == 0 && self.shelves.iter().all(|s| s.carts.is_empty())
    }

    /// Is the Pixel Bar on the shelf now?
    pub(super) fn pixel_bar_on(&self) -> bool {
        self.settings.info_bar_mode() == InfoBar::Pixel
            && self.game.is_none() && !self.shelf_first_run()
    }

    /// The name a shelf is called when it comes on screen (L1/R1).
    fn rack_name(index: usize) -> &'static str {
        match index {
            RECENTS_RACK => "RECENTS",
            FAVORITES_RACK => "FAVOURITES",
            VIDEO_RACK => "Game Boy Advance Video",
            TEST_RACK => "3.0 TEST",
            i => Platform::ALL.get(i).map_or("", |p| p.name()),
        }
    }

    /// Where a notice can go in the bar: over the shelf or the open cart. Over a
    /// menu or the shelves page the notice stays where it is.
    fn pixel_notice_place(&self) -> bool {
        matches!(self.overlay, ShelfOverlay::None | ShelfOverlay::Core) && !self.footer_feedback_menu()
    }

    /// The shelf's notice ("Added to Favorites", ...) as the Pixel Bar shows it.
    pub(super) fn pixel_notice(&self) -> Option<String> {
        if !self.pixel_bar_on() || !self.pixel_notice_place() { return None; }
        self.shelf_toast.as_ref().map(|(words, ..)| words.clone())
    }

    /// The housing colour and bevel of the slot under the selected cart, for the
    /// Pixel Bar's frame; the theme's plain housing when there is no picture.
    pub(super) fn slot_edge(&self) -> slot_ui::SlotEdge {
        let shelf = &self.shelves[self.active];
        pick_slot_faces(self.slot_faces, self.home_slot_faces, shelf.carts.get(shelf.index))
            .and_then(|(_, front)| self.slot_edges.iter().find(|(tex, _)| *tex == front).map(|(_, e)| *e))
            .unwrap_or(slot_ui::SlotEdge { tint: slot_ui::housing(), bevel: 0.0 })
    }

    /// Settings > Interface > Status Bar > Pixel: an LED matrix display in a
    /// straight frame the colour of the console's slot, across the top of the
    /// screen or joined to the slot at the bottom. At its left, in order: the
    /// console's name when it changes, the title (with the letter, in red,
    /// when a letter jump brought it) for a moment after the selection
    /// changes, a status message, and then the title or the clock. At its
    /// right the time (when the title has the left), the icons and the battery.
    pub(super) fn pixel_bar_draws(&mut self, bottom: bool, out: &mut Vec<Draw>) {
        use slot_ui::pixel_bar::{self as bar, Matrix, Right};
        let m = Matrix::new(out_w());
        let (w, y0) = (out_w() as f32, if bottom { OUT_H as f32 - bar::BAR_H } else { 0.0 });
        let names = self.settings.show_titles;
        let now = Instant::now();
        let since = |t: Instant| now.duration_since(t).as_millis() as u64;
        let clock = self.settings.pixel_clock.then(|| self.clock_text.clone()).filter(|c| !c.is_empty());

        // The right side.
        let right = Right {
            clock: if names { clock.clone() } else { None },
            icons: pixel_icons(PIXEL_ICONS.load(Ordering::Acquire)),
            battery: self.battery.map(|b| (b.percent, b.charge == slot_power::Charge::Charging)),
        };
        // Made again only when what it shows changes (a minute, an icon).
        let stale = !matches!(&self.pixel_bar.base, Some((_, bm, br, _)) if *bm == m && *br == right);
        if stale {
            let (leds, first) = bar::draw_right(m, &right);
            let face = bar::led_face(&leds, true);
            let tex = match self.pixel_bar.base {
                Some((tex, ..)) => { self.gpu.update_texture(tex, face.w, face.h, &face.rgba); tex }
                None => self.gpu.create_texture(face.w, face.h, &face.rgba),
            };
            self.pixel_bar.base = Some((tex, m, right, first));
        }
        let Some((base_tex, _, _, first)) = self.pixel_bar.base else { return };

        // What the shelf just did: the title of a new selection (a game, or a
        // letter jump) and a new console's name.
        let key = (self.active, self.shelves.get(self.active).map_or(0, |s| s.index),
                   self.shelves.get(self.active).map_or(0, |s| s.carts.len()));
        if self.pixel_bar.title.0 != key {
            let title = self.shelves.get(self.active)
                .and_then(|s| s.carts.get(s.index)).map(slot_ui::label_text).unwrap_or_default();
            // Another game on the same shelf ends the console's name at once, and
            // any letter still sliding out.
            if self.pixel_bar.title.0.0 == key.0 { self.platform_shown_at = None; }
            self.pixel_bar.letter = None;
            self.pixel_bar.title = (key, title);
            self.pixel_bar.game_since = Some(now);
        }
        // A letter jump: its letter goes before the title, then slides out with it.
        if self.letter_shown_at != self.pixel_bar.letter_seen {
            self.pixel_bar.letter_seen = self.letter_shown_at;
            if let Some(began) = self.letter_shown_at {
                self.pixel_bar.letter = self.shelves.get(self.active).and_then(Shelf::selected_letter).map(|c| (c, began));
            }
        }
        let letter_text = |c: char| format!("[{c}] ");
        // With the names on it slides out with the title; without, it just waits.
        let letter_slid = match self.pixel_bar.letter {
            Some((c, began)) if names => bar::letter_slide(since(began), bar::letter_cols(&letter_text(c))),
            Some((_, began)) => (since(began) < bar::START_HOLD_MS).then_some(0),
            None => None,
        };
        if letter_slid.is_none() { self.pixel_bar.letter = None; }
        let letter = self.pixel_bar.letter.map(|(c, _)| c);
        let console = self.platform_shown_at.filter(|t| platform_name_running(since(*t))).map(|_| Self::rack_name(self.active));
        let notice = self.pixel_notice();
        let game_event = self.pixel_bar.game_since.is_some_and(|t| since(t) < PIXEL_GAME_MS);
        let event = console.is_some() || notice.is_some() || game_event || letter.is_some();

        // A status message holds the left for a while; events come first, and it
        // comes back after them.
        self.refresh_task_pill();
        match self.task_pill_now() {
            Some((kind, _, words, more)) => {
                let text = if more > 0 { format!("{words} +{more}") } else { words };
                match &mut self.pixel_bar.message {
                    Some((t, _, began)) if *t == text => { if event { *began = now; } }
                    other => *other = Some((text, kind, now)),
                }
            }
            None => self.pixel_bar.message = None,
        }
        let message = self.pixel_bar.message.as_ref()
            .filter(|(_, _, began)| since(*began) < PIXEL_MESSAGE_MS)
            .map(|(text, kind, _)| (text.clone(), if *kind == TASK_PROBLEM { [255, 60, 50] } else { bar::AMBER }));

        let title = self.pixel_bar.title.1.clone();
        let mut spans: Vec<(String, bar::Rgb)> = Vec::new();
        if let Some(name) = console {
            spans.push((name.to_string(), bar::AMBER));
        } else if let Some(words) = notice {
            spans.push((words, bar::AMBER));
        } else if event && (names || letter.is_some()) {
            if let Some(letter) = letter { spans.push((letter_text(letter), bar::LETTER)); }
            if names && !title.is_empty() { spans.push((title, bar::TEXT)); }
        } else if let Some((text, colour)) = message {
            spans.push((text, colour));
        } else if names {
            if !title.is_empty() { spans.push((title, bar::TEXT)); }
        } else if let Some(c) = clock {
            spans.push((c, bar::TEXT));
        }
        let mut animating = self.pixel_bar.message.as_ref().is_some_and(|(_, _, began)| since(*began) < PIXEL_MESSAGE_MS)
            || event || self.pixel_bar.game_since.is_some_and(|t| since(t) < PIXEL_GAME_MS + 100);

        let mut strip_draw = None;
        if !spans.is_empty() {
            let changed = !matches!(&self.pixel_bar.strip, Some((_, sm, old, _)) if *sm == m && *old == spans);
            if changed {
                let parts: Vec<(&str, bar::Rgb)> = spans.iter().map(|(t, c)| (t.as_str(), *c)).collect();
                let strip = bar::draw_strip(m, &parts);
                let face = bar::led_face(&strip, false);
                let tex = match self.pixel_bar.strip {
                    Some((tex, ..)) => { self.gpu.update_texture(tex, face.w, face.h, &face.rgba); tex }
                    None => self.gpu.create_texture(face.w, face.h, &face.rgba),
                };
                // The letter going away leaves the title to slide on at once.
                let letter_left = matches!(&self.pixel_bar.strip, Some((_, _, old, _)) if old.len() == 2 && old[1..] == spans[..]);
                self.pixel_bar.scroll_since = if letter_left {
                    now.checked_sub(Duration::from_millis(bar::START_HOLD_MS)).unwrap_or(now)
                } else { now };
                self.pixel_bar.strip = Some((tex, m, spans, strip.cols as i32));
            }
            if let Some((tex, _, _, cols)) = self.pixel_bar.strip {
                // From a gap before the text to the right side's first column.
                let from = m.margin() - 1;
                let window = (first - from).max(1);
                let (slid, alpha, moving) = match (letter_slid, self.pixel_bar.letter) {
                    // The letter and the title slide together until the letter is out.
                    (Some(slid), Some(_)) if names => (slid, 1.0, true),
                    _ => bar::marquee(since(self.pixel_bar.scroll_since), cols, window),
                };
                animating |= moving;
                strip_draw = Some((tex, cols, from, window, slid, alpha));
            }
        }
        self.pixel_bar.animating = animating;

        // The frame is the colour of the slot's housing, and at the bottom reaches up
        // over the slot's dark bottom bevel so the two are one piece.
        let slot = self.slot_edge();
        let tint = slot.tint;
        let ring = [tint[0] * 0.5, tint[1] * 0.5, tint[2] * 0.5, 1.0];
        let up = if bottom { slot.bevel.ceil() + 1.0 } else { 0.0 };
        let (f, panel_y) = (bar::FRAME, y0 + bar::FRAME);
        let (panel_x, panel_w, panel_h) = (f, w - 2.0 * f, Matrix::panel_h());
        out.push(Draw::Ink(None));
        out.push(Draw::Rect { x: 0.0, y: y0 - up, w, h: bar::BAR_H + up, colour: tint });
        // A thin shaded ring where the frame meets the panel.
        out.push(Draw::Rect { x: panel_x - 1.0, y: panel_y - 1.0, w: panel_w + 2.0, h: panel_h + 2.0, colour: ring });
        out.push(Draw::Tex { x: panel_x, y: panel_y, w: panel_w, h: panel_h, tex: base_tex, alpha: 1.0 });
        if let Some((tex, cols, from, window, slid, alpha)) = strip_draw {
            let cell = m.cell_w();
            out.push(Draw::Span(Some(slot_gfx::Span {
                left: panel_x + from as f32 * cell, right: panel_x + (from + window) as f32 * cell,
                feather_left: 0.0, feather_right: 0.0,
            })));
            out.push(Draw::Tex {
                x: panel_x + (from - slid) as f32 * cell, y: panel_y, w: cols as f32 * cell, h: panel_h, tex, alpha,
            });
            out.push(Draw::Span(None));
        }
        if !bottom {
            // The bar casts a soft shadow on the screen below it: a one-texel-wide
            // ramp stretched across, which the GPU filters smooth.
            const RAMP: usize = 32;
            let shadow = match self.pixel_bar.shadow {
                Some(tex) => tex,
                None => {
                    let mut rgba = Vec::with_capacity(RAMP * 4);
                    for i in 0..RAMP {
                        let t = (i as f32 + 0.5) / RAMP as f32;
                        rgba.extend_from_slice(&[0, 0, 0, (0.36 * (1.0 - t).powi(2) * 255.0).round() as u8]);
                    }
                    let tex = self.gpu.create_texture(1, RAMP as u32, &rgba);
                    self.pixel_bar.shadow = Some(tex);
                    tex
                }
            };
            out.push(Draw::Tex { x: 0.0, y: y0 + bar::BAR_H, w, h: 9.0, tex: shadow, alpha: 1.0 });
        }
    }

    /// What Android is asked while the Pixel Bar is on: report the icons, draw none.
    pub(super) fn pixel_flags(&self) -> i32 {
        let mut flags = 1 | INDICATOR_PIXEL_BAR;
        if self.settings.show_wifi { flags |= 2; }
        if self.settings.show_bluetooth { flags |= 4; }
        if self.settings.show_integrations { flags |= 8; }
        if self.settings.apps_running_only { flags |= 128; }
        flags
    }

    /// The closed Rotate's status, where the Status Bar grows its clock and
    /// battery: the Pixel Bar shows itself instead, at its own size and with no
    /// zoom, fading in with the cover (`alpha`); with OFF there is none.
    pub(super) fn push_lid_status_bar(&mut self, dark: bool, alpha: f32, commands: &mut Vec<Draw>) {
        match self.settings.info_bar_mode() {
            InfoBar::Status => self.push_lid_status(dark, alpha, commands),
            InfoBar::Pixel => {
                SHELF_INDICATOR_FLAGS.store(self.pixel_flags(), Ordering::Release);
                let bottom = self.settings.pixel_bottom;
                let mut bar = Vec::new();
                self.pixel_bar_draws(bottom, &mut bar);
                commands.extend(bar.into_iter().map(|d| lid_place(d, 0.0, 0.0, 1.0, 0.0, alpha)));
            }
            InfoBar::Off => {}
        }
    }
}
