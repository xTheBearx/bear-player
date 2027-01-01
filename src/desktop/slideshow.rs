//! Map still-image controls to the slideshow clock on the event thread.

use super::*;
use dials::Dial;
use engine::SLIDE_SECONDS;

const PLAY_INTERVAL: usize = 4; // Five seconds per picture.

impl Player {
    pub(crate) fn reset_track(&mut self) {
        self.leave_video();
        self.ui.tiles.reset();
        self.ui.analysis.reset();
        self.clear_preview();
        self.ui.scrub = false;
        if self.ui.focus == Some(Dial::Interval) {
            self.ui.focus = None;
        }
    }

    pub(crate) fn is_still(&self) -> bool {
        self.media.as_ref().is_some_and(|m| m.source.still)
    }

    pub(crate) fn playback_rate(&self) -> f64 {
        if self.is_still() { 1. } else { self.speed }
    }

    pub(crate) fn open_slide(&mut self, media: &mut Playback) {
        if media.source.still {
            self.ui.picture.refresh_native(media);
            self.loader.time_slide(media);
            self.playing &= self.loader.interval != 0;
            self.audio.pause();
        }
    }

    /// Explicit Play opts into a five-second slideshow from Manual.
    pub(crate) fn play_manual_slide(&mut self) -> bool {
        if self.is_still() && self.loader.interval == 0 {
            self.set_interval(PLAY_INTERVAL);
            return true;
        }
        false
    }

    pub(super) fn cycle_interval(&mut self) {
        self.set_interval((self.loader.interval + 1) % SLIDE_SECONDS.len());
        if !self.is_still() {
            self.msg = format!("Slideshow · {}", self.loader.interval_label());
        }
    }

    pub(super) fn set_interval(&mut self, index: usize) {
        self.loader.interval = index;
        if let Some(m) = self.media.as_mut().filter(|m| m.source.still) {
            self.loader.time_slide(m);
            self.pos = 0.;
            self.head = 0.;
            self.playing = index != 0;
            self.stopped = false;
        }
    }

    pub(super) fn grab_track(&mut self, action: Action, x: i32, clicks: u8) {
        let slide = matches!(action, Action::Interval);
        if slide != self.is_still() {
            return;
        }
        if slide {
            self.ui.focus = Some(Dial::Interval);
            if clicks.is_multiple_of(2) {
                self.ui.scrub = false;
                self.set_interval(0);
                return;
            }
        }
        self.ui.scrub = true;
        self.scrub(x);
    }

    pub(super) fn scrub(&mut self, x: i32) {
        let (left, width, _) = self.ui.track;
        let part = (f64::from(x) - f64::from(left)) / f64::from(width.max(1));
        if self.is_still() {
            let last = (SLIDE_SECONDS.len() - 1) as f64;
            self.set_interval((part.clamp(0., 1.) * last).round() as usize);
        } else if let Some(m) = &self.media {
            self.seek(part * m.duration());
        }
    }

    pub(super) fn interval_wheel(&mut self, y: i32) -> bool {
        if !self.is_still() {
            return false;
        }
        let (x, top) = self.ui.mouse;
        if !matches!(self.hit(x, top), Some(Action::Interval)) {
            return false;
        }
        self.ui.focus = Some(Dial::Interval);
        self.nudge(Dial::Interval, y.signum());
        true
    }

    pub(super) fn interval_key(&mut self, key: K) -> bool {
        if key == K::Tab {
            self.ui.focus = Some(Dial::Interval);
            return true;
        }
        if self.ui.focus != Some(Dial::Interval) {
            return false;
        }
        match key {
            K::Left | K::Down => self.nudge(Dial::Interval, -1),
            K::Right | K::Up => self.nudge(Dial::Interval, 1),
            K::Home => self.set_interval(0),
            K::End => self.set_interval(SLIDE_SECONDS.len() - 1),
            K::Escape => self.ui.focus = None,
            _ => return false,
        }
        true
    }
}
