//! Starting the running game over without unloading its core.
use super::*;

impl GameSession {
    /// Restart the game from its beginning (libretro's `retro_reset`).
    /// Battery SRAM stays in memory for a later Save & Eject; every
    /// speculative timeline (Run-Ahead, Preemptive Frames, rewind, undo)
    /// belongs to the old game and is cleared.
    pub fn reset(&mut self) -> Result<(), String> {
        if self.in_multiplayer() || self.requires_relaunch() {
            return Err("Reset is unavailable during Multiplayer.".into());
        }
        if self.runahead_rollback_failed {
            return Err("Run-Ahead state unsafe; restart from disk".into());
        }
        self.core.reset();
        self.runahead_video.clear();
        self.runahead_state.clear();
        self.preempt.clear();
        self.rewind.clear();
        self.rewind_frames = 0;
        self.frame_count = 0;
        self.last_step_timings = FrameStepTimings::default();
        self.pending_undo = None;
        if !self.cheats.is_empty() {
            self.apply_cheats();
        }
        Ok(())
    }
}
