//! Frame Blending for the cores that have no option for it (NES, SNES,
//! Mega Drive, Master System, Game Gear, Neo Geo Pocket, WonderSwan, Lynx):
//! each picture is mixed with the previous one before it is uploaded, so
//! every shader draws the mixed picture. A sprite a game shows every other
//! frame becomes a steady half-transparent one, as on the slow screens of
//! the time. The Game Boy cores blend themselves (game.rs).

/// What to mix a picture with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Off,
    /// Half the picture, half the one before.
    Mix,
    /// Mix only the pixels that alternate between two colours every other
    /// frame, as mGBA's Smart blend does.
    MixSmart,
    /// Half the picture, half what was last shown: a fading trail.
    Ghosting,
}

#[derive(Default)]
pub struct FrameBlend {
    /// The last picture (Mix), the last mixed picture (Ghosting), or the
    /// last picture (MixSmart).
    prev1: Vec<u8>,
    /// MixSmart: the pictures two and three frames before.
    prev2: Vec<u8>,
    prev3: Vec<u8>,
    out: Vec<u8>,
    size: (u32, u32),
    mode: Mode,
    /// Frames stored since the start (MixSmart needs three to compare).
    frames: u8,
}

impl FrameBlend {
    /// The picture to upload for `frame` (XRGB8888 bytes, `size` pixels).
    /// The first picture, or one of a new size, is shown as it is.
    pub fn apply<'a>(&'a mut self, mode: Mode, frame: &'a [u8], size: (u32, u32)) -> &'a [u8] {
        if mode == Mode::Off {
            self.reset();
            return frame;
        }
        if self.mode != mode || self.size != size || self.prev1.len() != frame.len() {
            self.reset();
            self.mode = mode;
            self.size = size;
            self.prev1.extend_from_slice(frame);
            if mode == Mode::MixSmart {
                self.prev2.resize(frame.len(), 0);
                self.prev3.resize(frame.len(), 0);
            }
            self.frames = 1;
            return frame;
        }
        self.out.resize(frame.len(), 0);
        match mode {
            Mode::Mix => {
                for ((out, &now), &before) in self.out.iter_mut().zip(frame).zip(&self.prev1) {
                    *out = ((u16::from(now) + u16::from(before) + 1) / 2) as u8;
                }
                self.prev1.copy_from_slice(frame);
            }
            Mode::Ghosting => {
                for ((out, &now), &before) in self.out.iter_mut().zip(frame).zip(&self.prev1) {
                    *out = ((u16::from(now) + u16::from(before) + 1) / 2) as u8;
                }
                self.prev1.copy_from_slice(&self.out);
            }
            Mode::MixSmart => {
                self.mix_smart(frame);
                self.prev3.copy_from_slice(&self.prev2);
                self.prev2.copy_from_slice(&self.prev1);
                self.prev1.copy_from_slice(frame);
                self.frames = self.frames.saturating_add(1);
            }
            Mode::Off => unreachable!("Off returned above"),
        }
        &self.out
    }

    /// Mix only the pixels whose colour alternates between two frames, as
    /// mGBA's `mix_smart`: keep the rest sharp.
    fn mix_smart(&mut self, frame: &[u8]) {
        let frames = self.frames;
        let (prev1, prev2, prev3, out) =
            (&self.prev1, &self.prev2, &self.prev3, &mut self.out);
        for x in (0..frame.len()).step_by(4) {
            let end = (x + 4).min(frame.len());
            let curr = &frame[x..end];
            let p1 = &prev1[x..end];
            let p2 = &prev2[x..end];
            let p3 = &prev3[x..end];
            // The first two pictures cannot show a flicker. From the third,
            // a pixel equal to the one two frames before is alternating;
            // from the fourth, mGBA's full test also catches the tail of a
            // flicker that just stopped.
            let mix = if frames >= 3 {
                (curr == p2 || p1 == p3) && curr != p1 && curr != p3 && p1 != p2
            } else if frames == 2 {
                curr == p2 && curr != p1 && p1 != p2
            } else {
                false
            };
            for i in x..end {
                out[i] = if mix {
                    ((u16::from(frame[i]) + u16::from(prev1[i]) + 1) / 2) as u8
                } else {
                    frame[i]
                };
            }
        }
    }

    /// Forget the last picture: the next one starts afresh (a state load,
    /// a rewind, another game).
    pub fn reset(&mut self) {
        self.prev1.clear();
        self.prev2.clear();
        self.prev3.clear();
        self.mode = Mode::Off;
        self.frames = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_shows_the_picture_untouched() {
        let mut blend = FrameBlend::default();
        assert_eq!(blend.apply(Mode::Off, &[10, 20], (1, 1)), &[10, 20]);
    }

    #[test]
    fn mix_halves_a_sprite_shown_every_other_frame() {
        let mut blend = FrameBlend::default();
        let (on, off) = ([200u8, 0, 0, 0], [0u8, 0, 0, 0]);
        assert_eq!(blend.apply(Mode::Mix, &on, (1, 1)), &on, "the first picture as it is");
        assert_eq!(blend.apply(Mode::Mix, &off, (1, 1)), &[100, 0, 0, 0]);
        assert_eq!(blend.apply(Mode::Mix, &on, (1, 1)), &[100, 0, 0, 0], "steady, not flickering");
    }

    #[test]
    fn smart_mix_blends_only_an_alternating_pixel() {
        let mut blend = FrameBlend::default();
        let a = [200u8, 0, 0, 0];
        let b = [0u8, 0, 0, 0];
        let still = [12u8, 34, 56, 0];
        let frame = |left: [u8; 4], right: [u8; 4]| [left, right].concat();
        assert_eq!(blend.apply(Mode::MixSmart, &frame(a, still), (2, 1)), frame(a, still));
        assert_eq!(blend.apply(Mode::MixSmart, &frame(b, still), (2, 1)), frame(b, still));
        let mixed = frame([100, 0, 0, 0], still);
        assert_eq!(blend.apply(Mode::MixSmart, &frame(a, still), (2, 1)), mixed,
            "the flickering pixel mixes once it alternates, the steady pixel stays");
        assert_eq!(blend.apply(Mode::MixSmart, &frame(b, still), (2, 1)), mixed,
            "and stays mixed on the next frame");
    }

    #[test]
    fn smart_mix_leaves_a_changing_picture_sharp() {
        let mut blend = FrameBlend::default();
        let frames = [[10u8, 0, 0, 0], [80, 0, 0, 0], [160, 0, 0, 0], [240, 0, 0, 0]];
        for frame in frames {
            assert_eq!(blend.apply(Mode::MixSmart, &frame, (1, 1)), frame);
        }
    }

    #[test]
    fn ghosting_leaves_a_fading_trail() {
        let mut blend = FrameBlend::default();
        blend.apply(Mode::Ghosting, &[200], (1, 1));
        assert_eq!(blend.apply(Mode::Ghosting, &[0], (1, 1)), &[100]);
        assert_eq!(blend.apply(Mode::Ghosting, &[0], (1, 1)), &[50]);
        assert_eq!(blend.apply(Mode::Ghosting, &[0], (1, 1)), &[25]);
    }

    #[test]
    fn a_new_size_starts_afresh() {
        let mut blend = FrameBlend::default();
        blend.apply(Mode::Mix, &[200], (1, 1));
        assert_eq!(blend.apply(Mode::Mix, &[0, 0], (2, 1)), &[0, 0]);
    }
}
