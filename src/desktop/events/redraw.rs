//! Select visible changes independently of playback and input polling.

use super::*;

// Background jobs can update text or artwork without an SDL event. Recheck
// quiet windows occasionally. Input, new frames and animations never wait
// for this fallback.
const BACKGROUND: Duration = Duration::from_secs(1);
const PROGRESS: Duration = Duration::from_millis(100);
const METER: Duration = Duration::from_millis(33);
const SLIDE: Duration = Duration::from_millis(400);

#[derive(Default, Copy, Clone, PartialEq)]
struct Visible {
    generation: u64,
    frame: Option<usize>,
    media: bool,
    playing: bool,
    waiting: bool,
    hidden: bool,
    menu: Option<Menu>,
    volume: f32,
    loud: bool,
    track: (usize, usize),
    position: Option<f64>,
    progress: bool,
}

impl Visible {
    fn read(p: &Player) -> Self {
        let ui = &p.ui;
        let m = p.media.as_ref();
        let job = ui.mend.busy() || ui.analysis.busy() || ui.defaults.busy() || ui.updates.busy();
        Self {
            generation: ui.generation,
            frame: m.and_then(|m| m.output.shown),
            media: m.is_some(),
            playing: p.playing,
            waiting: p.loader.busy() || m.is_some_and(|m| m.waiting),
            hidden: ui.hidden,
            menu: ui.menu,
            volume: p.volume,
            loud: ui
                .loud
                .is_some_and(|t| t.elapsed() < Duration::from_millis(1500)),
            track: (p.idx, p.list.len()),
            position: (!p.playing).then_some(p.pos),
            progress: job || ui.gallery.active() || ui.feedback.result().is_some(),
        }
    }

    fn interval(&self, spectrum: bool) -> Duration {
        if self.playing && spectrum {
            METER
        } else if self.progress || self.waiting || self.menu.is_some() {
            PROGRESS
        } else if self.playing && self.frame.is_none() {
            Duration::from_millis(200)
        } else if self.playing {
            PROGRESS
        } else {
            BACKGROUND
        }
    }
}

#[derive(Default)]
pub(super) struct Redraw {
    last: Option<(Visible, Instant)>,
    invalid: bool,
    message: String,
    slide: Option<Instant>,
    controls: Option<Instant>,
    pub picture_only: bool,
}

impl Redraw {
    pub fn invalidate(&mut self) {
        self.invalid = true;
    }

    pub fn needed(&mut self, p: &Player, now: Instant, active: bool) -> bool {
        let state = Visible::read(p);
        let interval = state.interval(p.sound.spectrum);
        if p.is_still()
            && self
                .last
                .is_none_or(|(s, _)| s.generation != state.generation)
        {
            self.slide = Some(now);
        }
        let animate = active
            || self
                .slide
                .is_some_and(|t| now.saturating_duration_since(t) < SLIDE);
        if !self.due(state, now, interval, animate) && self.message == p.msg {
            return false;
        }
        self.picture_only =
            !animate && self.message == p.msg && self.frame_alone(state, now) && retain_controls(p);
        if !self.picture_only {
            self.controls = Some(now);
        }
        self.message.clone_from(&p.msg);
        self.last = Some((state, now));
        self.invalid = false;
        true
    }

    fn frame_alone(&self, state: Visible, now: Instant) -> bool {
        let Some((mut previous, _)) = self.last else {
            return false;
        };
        if self.invalid || previous.frame.is_none() || previous.frame == state.frame {
            return false;
        }
        previous.frame = state.frame;
        state == previous
            && state.playing
            && state.frame.is_some()
            && !state.progress
            && !state.waiting
            && !state.loud
            && self
                .controls
                .is_some_and(|t| now.saturating_duration_since(t) < PROGRESS)
    }

    fn due(&self, state: Visible, now: Instant, interval: Duration, active: bool) -> bool {
        self.invalid
            || active
            || self.last.is_none_or(|(old, when)| {
                old != state || now.saturating_duration_since(when) >= interval
            })
    }
}

fn retain_controls(p: &Player) -> bool {
    let ui = &p.ui;
    ui.software
        && !ui.full
        && !ui.hidden
        && !ui.facts
        && !p.is_still()
        && ui.menu.is_none()
        && ui.capture.tile.is_none()
        && !ui.tooltip.visible
        && !ui.compare.active()
        && ui.focused_control().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_windows_wait_but_input_and_visible_changes_paint_immediately() {
        let now = Instant::now();
        let old = Visible::default();
        let mut draws = Redraw::default();
        assert!(draws.due(old, now, BACKGROUND, false));
        draws.last = Some((old, now));
        let tick = now + Duration::from_millis(16);
        assert!(!draws.due(old, tick, BACKGROUND, false));
        assert!(draws.due(old, tick, BACKGROUND, true));
        assert!(draws.due(old, now + BACKGROUND, BACKGROUND, false));
        let changed = |edit: fn(&mut Visible)| {
            let mut state = old;
            edit(&mut state);
            assert!(draws.due(state, tick, BACKGROUND, false));
        };
        changed(|s| s.generation = 1);
        changed(|s| s.frame = Some(0));
        changed(|s| s.playing = true);
        changed(|s| s.position = Some(42.));
        changed(|s| s.waiting = true);
        changed(|s| s.hidden = true);
        changed(|s| s.menu = Some(Menu::Main));
        draws.invalidate();
        assert!(draws.due(old, tick, BACKGROUND, false));
    }

    #[test]
    fn picture_cache_expires_even_when_frames_arrive_continuously() {
        let t = Instant::now();
        let first = Visible {
            playing: true,
            frame: Some(0),
            ..Default::default()
        };
        let mut cache = Redraw {
            controls: Some(t),
            last: Some((first, t)),
            ..Default::default()
        };
        let next = Visible {
            frame: Some(1),
            ..first
        };
        assert!(cache.frame_alone(next, t + METER));
        assert!(!cache.frame_alone(next, t + PROGRESS));
        let mut changed = next;
        changed.volume = 0.4;
        assert!(!cache.frame_alone(changed, t));
        changed = next;
        changed.generation = 2;
        assert!(!cache.frame_alone(changed, t));
        cache.invalidate();
        assert!(!cache.frame_alone(next, t));
    }

    #[test]
    fn advancing_frames_preempt_progress_and_meter_deadlines() {
        let now = Instant::now();
        let old = Visible {
            playing: true,
            frame: Some(1),
            ..Default::default()
        };
        let draws = Redraw {
            last: Some((old, now)),
            ..Default::default()
        };
        assert_eq!(old.interval(false), PROGRESS);
        assert_eq!(old.interval(true), METER);
        assert!(!draws.due(old, now + METER, PROGRESS, false));
        assert!(draws.due(old, now + METER, METER, false));
        let next = Visible {
            frame: Some(2),
            ..old
        };
        assert!(draws.due(next, now, PROGRESS, false));
        assert_eq!(Visible::default().interval(true), BACKGROUND);
    }
}
