//! Keep still-image timing independent of the decoder and video speed.

use super::{Loader, Playback};

/// Zero is the manual stop. Only timed stops have a deadline.
pub const SLIDE_SECONDS: [u8; 8] = [0, 1, 2, 3, 5, 10, 15, 30];

impl Loader {
    pub fn interval_label(&self) -> String {
        match SLIDE_SECONDS[self.interval] {
            0 => "Manual".into(),
            1 => "1 second".into(),
            n => format!("{n} seconds"),
        }
    }

    /// Even a held image needs a finite, positive frame rate in the worker.
    pub(super) fn seconds(&self) -> f64 {
        SLIDE_SECONDS[self.interval].max(1) as f64
    }

    /// A still always uses the same decoded frame. Update only its clock,
    /// including when the setting changed while the file was opening.
    pub fn time_slide(&self, m: &mut Playback) {
        if m.source.still {
            m.source.duration = SLIDE_SECONDS[self.interval] as f64;
            m.source.fps = self.seconds().recip();
        }
    }
}
