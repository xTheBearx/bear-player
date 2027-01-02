//! Drive the audio queue, position and input controls on the SDL thread.

use super::*;

// When rendering falls behind, bound the audio lead to 150 ms of playback.
fn audio_horizon(
    duration: f64,
    has_frames: bool,
    (pos, speed): (f64, f64),
    marks: [Option<f64>; 2],
) -> f64 {
    let mut horizon = if has_frames {
        duration.min(pos + 0.15 * speed)
    } else {
        duration
    };
    if let [Some(_), Some(end)] = marks {
        horizon = horizon.min(end)
    }
    horizon
}

#[test]
fn audio_lead_obeys_video_rate_and_only_complete_loop_marks() {
    let clock = (2., 2.);
    assert_eq!(audio_horizon(10., true, clock, [None; 2]), 2.3);
    assert_eq!(audio_horizon(2.1, true, clock, [None; 2]), 2.1);
    assert_eq!(audio_horizon(10., false, clock, [None, Some(3.)]), 10.);
    assert_eq!(audio_horizon(10., false, clock, [Some(1.), Some(3.)]), 3.);
    assert_eq!(audio_horizon(10., true, clock, [Some(1.), Some(2.2)]), 2.2);
}

// Track the device without copying its stair-step queue sizes into the
// video clock. Never lead the sound or trail it by more than one callback.
fn video_clock(previous: f64, played: f64, elapsed: f64, period: f64) -> f64 {
    let reached = played.max(previous);
    (previous + elapsed).clamp((reached - period).max(previous), reached)
}

#[test]
fn picture_clock_smooths_queue_steps_and_stops_with_the_device() {
    let time = video_clock(0.1, 0.121, 0.016, 0.011);
    assert!((time - 0.116).abs() < 1e-9);
    assert_eq!(video_clock(time, 0.121, 0.016, 0.011), 0.121);
    assert_eq!(video_clock(0.121, 0.121, 0.1, 0.011), 0.121);
    assert_eq!(video_clock(0.121, 0.11, 0.1, 0.011), 0.121);
    assert_eq!(video_clock(0., 1., 0.016, 0.01), 0.99);
    assert_eq!(video_clock(0., 1., 0.016, 0.), 1.);
}

impl Player {
    pub(super) fn tick(&mut self, dt: f64) -> Result<(), engine::Failure> {
        self.poll_open();
        self.ui.behind = false;
        if !self.compare_ready() || !self.output_ready() {
            return Ok(());
        }
        self.preload();
        self.pass_gaps();
        let queued = self.queued();
        let Some(m) = &mut self.media else {
            return Ok(());
        };
        if !m.frame_ready(self.pos)? {
            self.audio.pause();
            return Ok(());
        }
        let previous = self.pos;
        if m.source.audio {
            if !self.advance_audio(queued, dt)? {
                return Ok(());
            }
        } else {
            let speed = self.playback_rate();
            let limit = previous + dt.max(0.25) * speed;
            self.head = (self.head + dt * speed).min(limit);
            self.pos = self.head
        }
        self.present_due(previous);
        self.finish_tick(previous)
    }

    fn compare_ready(&mut self) -> bool {
        match self.ui.compare.poll(self.pos) {
            Ok(false) => {
                self.audio.pause();
                self.ui.behind = false;
                false
            }
            Err(e) => {
                self.ui.compare.close();
                self.msg = e;
                true
            }
            Ok(true) => true,
        }
    }

    fn output_ready(&mut self) -> bool {
        if !self.playing {
            self.audio.pause();
            if self.audio.tired() {
                self.audio.sleep();
                // What had waited in the device is gone.
                self.seek_quietly()
            }
            return false;
        }
        let Some(m) = &self.media else { return true };
        if !m.source.audio {
            self.audio.retire();
            return true;
        }
        if self.audio.asleep() && !self.connect() {
            self.audio.hush()
        }
        if self.audio.due() {
            self.revive();
            if self.audio.silent() {
                self.audio.hush()
            }
        }

        true
    }

    fn render_audio(&mut self, queued: u32, horizon: f64, step: f64) -> Vec<f32> {
        let mut data = Vec::new();
        let Some(m) = &self.media else { return data };
        let channels = self.audio.spec().channels;
        let wide = channels > 2 && m.output.wide;
        for _ in queued..QUEUE_FRAMES {
            if self.head + 1e-9 >= horizon {
                self.head = self.head.max(horizon);
                break;
            }

            let Some(x) = self.mix_sample(channels, wide, step) else {
                break;
            };
            dsp::route(
                self.boost
                    .apply(x, self.volume, self.audio.spec().freq as f32),
                channels,
                self.audio.spread(),
                &mut data,
            );
            self.head += step
        }

        data
    }

    fn mix_sample(&mut self, channels: u8, wide: bool, step: f64) -> Option<dsp::Now> {
        let m = self.media.as_ref()?;
        let x = self.stretch.next(
            self.head,
            self.speed,
            (m.source.rate, self.audio.spec().freq as u32),
            |i| m.channels(i, wide).map(|x| dsp::fold(x, channels)),
        )?;
        let x = self.next.mix(
            x,
            wide,
            (
                m.duration() - self.head,
                (self.fade as f64).min(m.duration() * 0.5),
            ),
            step,
        );
        let x = self.sound.process(
            dsp::Now {
                x: x.map(|v| if v.is_finite() { v } else { 0. }),
                wide,
            },
            self.audio.spec().freq as f32,
        );
        Some(x)
    }

    /// A device stall or completed crossfade changes which clock to follow.
    fn advance_audio(&mut self, queued: u32, dt: f64) -> Result<bool, String> {
        let Some(m) = &self.media else {
            return Ok(false);
        };
        let duration = m.duration();
        let video = m.source.video && !m.source.still;
        let step = self.speed / self.audio.spec().freq as f64;

        let horizon = audio_horizon(
            duration,
            !m.output.frames.is_empty(),
            (self.pos, self.speed),
            self.marks,
        );
        let data = self.render_audio(queued, horizon, step);
        if !data.is_empty() {
            self.audio.queue_audio(&data)?
        }
        self.audio.resume();
        if self.audio.stuck() {
            self.unstick();
            return Ok(false);
        }
        if self.head + 1e-9 >= duration && self.next.ready {
            self.promote();
            return Ok(false);
        }
        self.position_from_audio(video, step, dt);
        Ok(true)
    }

    fn position_from_audio(&mut self, video: bool, step: f64, dt: f64) {
        let left = self.queued();
        let played = self.head - f64::from(left) * step;
        self.pos = if video && left != 0 {
            video_clock(
                self.pos,
                played,
                dt * self.speed,
                self.audio.period() * self.speed,
            )
        } else {
            played.max(self.pos)
        };
    }

    fn present_due(&mut self, previous: f64) {
        let Some(m) = &self.media else { return };
        // When a tick spans several frame boundaries, present the oldest
        // due frame first. Immediate subsequent cycles drain the backlog.
        if !m.output.frames.is_empty() {
            let next = m.timeline.frame(previous, m.source.fps) + 1;
            let deadline = m.timeline.start(next, m.source.fps);
            if (m.timeline.frame(self.pos, m.source.fps) > next || self.pos >= m.duration())
                && deadline < m.duration()
            {
                self.pos = deadline;
                self.ui.behind = true;
            }
        }
    }

    fn finish_tick(&mut self, previous: f64) -> Result<(), engine::Failure> {
        if let [Some(a), Some(b)] = self.marks
            && self.pos + 1e-9 >= b
        {
            self.seek(a);
            return Ok(());
        }

        let before_end = self.media.as_ref().is_some_and(|m| self.pos < m.duration());
        if before_end && self.ui.compare.active() && !self.compare_ready() {
            return Ok(());
        }
        let Some(m) = &mut self.media else {
            return Ok(());
        };
        if self.pos < m.duration() && !m.frame_ready(self.pos)? {
            self.pos = previous;
            self.audio.pause();
            self.ui.behind = false;
            return Ok(());
        }
        if self.pos >= m.duration() {
            let live = m.source.live;
            self.finish_playback(live);
        }
        Ok(())
    }

    fn finish_playback(&mut self, live: bool) {
        if live {
            self.stop();
            self.msg = "Radio stream ended".into();
            return;
        }
        if self.repeat {
            self.seek(0.)
        } else {
            self.seek(0.);
            self.advance(false)
        }
    }
}
