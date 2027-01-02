//! Wake the event thread at the next display timestamp, including VFR video.

use super::*;

const POLL: Duration = Duration::from_millis(4);
const UI: Duration = Duration::from_millis(16);

// Background sources such as external controls and folder watchers have no
// SDL event. Bound their latency while letting the OS wake us for input.
const BACKGROUND: Duration = Duration::from_millis(100);

fn audio_budget(queued: u32, rate: u32, meter: bool) -> Duration {
    // Refill by half the remaining queue. Leave several callbacks of slack.
    let cap = if meter { 16 } else { 40 };
    let ms = 500 * u64::from(queued) / u64::from(rate.max(1));
    Duration::from_millis(ms.clamp(4, cap))
}

fn interaction(p: &Player) -> bool {
    let ui = &p.ui;
    ui.labels.enabled
        || ui.drag.is_some()
        || ui.scrub
        || ui.menu.is_some()
        || ui.gallery.active()
        || ui.asking.is_some()
        || p.is_still() && p.playing
}

fn other_budget(p: &Player, quiet: bool) -> Duration {
    if !quiet || interaction(p) {
        return UI;
    }
    if p.playing && p.media.as_ref().is_some_and(|m| m.source.audio) {
        return audio_budget(p.queued(), p.audio.spec().freq as u32, p.sound.spectrum);
    }
    BACKGROUND
}

fn video_budget(
    timeline: &bear_player::Timeline,
    fps: f64,
    (pos, speed): (f64, f64),
    buffered: bool,
) -> Duration {
    let frame = timeline.frame(pos, fps);
    let next = timeline.start(frame.saturating_add(1), fps);
    let seconds = (next - pos) / speed;
    // A 60 Hz frame is just over 16 ms. Avoid waking up a fraction of
    // a millisecond before it, drawing the old picture and missing the new one.
    // During buffered playback one refresh per 30 fps frame is enough.
    // Keep the shorter input interval during interaction or underruns.
    let limit = if buffered { 0.035 } else { 0.020 };
    if seconds > 0. && seconds <= limit {
        Duration::from_secs_f64(seconds)
    } else {
        UI
    }
}

pub(super) fn budget(p: &Player, quiet: bool) -> Duration {
    if p.ui.behind {
        return Duration::ZERO;
    }
    let video = p.media.as_ref().filter(|m| m.source.video);
    if p.loader.busy()
        || video.is_some_and(|m| m.waiting && (p.playing || m.output.shown.is_none()))
    {
        return POLL;
    }
    let Some(m) = video.filter(|m| p.playing && !p.ui.scrub && !m.source.still) else {
        return other_budget(p, quiet);
    };
    let ready =
        m.buffered() > 0 && (!m.source.audio || p.queued() > p.audio.spec().freq as u32 / 20);
    let buffered = quiet && ready && p.ui.menu.is_none() && p.ui.drag.is_none();
    video_budget(&m.timeline, m.source.fps, (p.pos, p.speed), buffered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bear_player::Timeline;

    #[test]
    fn refill_before_underflow_and_allow_input_during_long_waits() {
        assert!(BACKGROUND > UI);
        assert_eq!(audio_budget(0, 48_000, false), POLL);
        assert_eq!(audio_budget(1920, 48_000, false), Duration::from_millis(20));
        assert_eq!(audio_budget(6144, 48_000, false), Duration::from_millis(40));
        assert_eq!(audio_budget(6144, 48_000, true), UI);
    }

    #[test]
    fn deadlines_follow_speed_and_unequal_display_times() {
        let t = Timeline::from_display_times(vec![0., 0.04, 0.055, 0.055, 0.09], 0.1).unwrap();
        assert_eq!(video_budget(&t, 30., (0., 1.), false), UI);
        assert_eq!(
            video_budget(&t, 30., (0.04, 1.), false),
            Duration::from_millis(15)
        );
        assert_eq!(
            video_budget(&t, 30., (0.04, 2.), false),
            Duration::from_micros(7500)
        );
        assert_eq!(video_budget(&t, 30., (0.055, 1.), false), UI);
        assert_eq!(video_budget(&t, 30., (0.09, 1.), false), UI);
    }

    #[test]
    fn wake_on_the_boundary_even_for_a_short_remaining_interval() {
        let t = Timeline::default();
        let slow = |ready| video_budget(&t, 30., (0., 1.), ready);
        assert_eq!(slow(false), UI);
        assert_eq!(slow(true), Duration::from_secs_f64(1. / 30.));
        let at = |pos| video_budget(&t, 60., (pos, 1.), false);
        assert_eq!(at(0.), Duration::from_secs_f64(1. / 60.));
        assert_eq!(at(0.016), Duration::from_nanos(666_667));
        assert_eq!(
            at(0.).saturating_sub(Duration::from_millis(20)),
            Duration::ZERO
        );
        assert_eq!(video_budget(&t, 0., (0., 1.), false), UI);
    }
}
