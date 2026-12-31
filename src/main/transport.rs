//! Drive the audio queue, position and input controls on the SDL thread.

use super::*;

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
        if m.audio {
            if !self.advance_audio(queued)? {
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
        let wide = channels > 2 && m.wide;
        for _ in queued..QUEUE_FRAMES {
            if self.head + 1e-9 >= horizon {
                self.head = self.head.max(horizon);
                break;
            }
            let Some(x) = self.stretch.next(
                self.head,
                self.speed,
                m.rate,
                self.audio.spec().freq as u32,
                |i| m.channels(i, wide).map(|x| dsp::fold(x, channels)),
            ) else {
                break;
            };
            let x = self.next.mix(
                x,
                wide,
                m.duration() - self.head,
                (self.fade as f64).min(m.duration() * 0.5),
                step,
            );
            let x = self.sound.process(
                dsp::Now {
                    x: x.map(|v| if v.is_finite() { v } else { 0. }),
                    wide,
                },
                self.audio.spec().freq as f32,
            );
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

    /// A device stall or completed crossfade changes which clock to follow.
    fn advance_audio(&mut self, queued: u32) -> Result<bool, String> {
        let Some(m) = &self.media else {
            return Ok(false);
        };
        let duration = m.duration();
        let step = self.speed / self.audio.spec().freq as f64;

        // Keep audio within a bounded lead when rendering falls behind.
        let mut horizon = if m.frames.is_empty() {
            m.duration()
        } else {
            m.duration().min(self.pos + 0.15 * self.speed)
        };
        if let [Some(_), Some(b)] = self.marks {
            horizon = horizon.min(b)
        }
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
        self.pos = (self.head
            - (self.audio.size() / (4 * self.audio.spec().channels as u32)) as f64 * step)
            .max(self.pos);

        Ok(true)
    }

    fn present_due(&mut self, previous: f64) {
        let Some(m) = &self.media else { return };
        // When a tick spans several frame boundaries, present the oldest
        // due frame first. Immediate subsequent cycles drain the backlog.
        if !m.frames.is_empty() {
            let next = m.timeline.frame(previous, m.fps) + 1;
            let deadline = m.timeline.start(next, m.fps);
            if (m.timeline.frame(self.pos, m.fps) > next || self.pos >= m.duration())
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
            if m.live {
                self.stop();
                self.msg = "Radio stream ended".into();
                return Ok(());
            }
            if self.repeat {
                self.seek(0.)
            } else {
                self.seek(0.);
                self.advance(false)
            }
        }
        Ok(())
    }

    pub(super) fn key(&mut self, k: K) {
        match k {
            K::Comma | K::Period => self.step_picture(k),
            K::LeftBracket | K::RightBracket | K::Backslash => self.loop_key(k),
            K::PageUp | K::PageDown => self.chapter_key(k),
            K::F3 => self.diagnostics = !self.diagnostics,
            K::Space => self.toggle_playback(),
            K::S => self.stop(),
            K::Left => self.seek(self.pos - 5.),
            K::Right => self.seek(self.pos + 5.),
            K::N => self.advance(true),
            K::P => self.previous(),
            K::R => {
                let all = self.ui.repeat_all;
                self.ui.repeat_all = self.repeat;
                self.repeat = !self.repeat && !all
            }
            _ => self.presentation_key(k),
        }
    }

    fn step_picture(&mut self, k: K) {
        let Some(m) = self.media.as_ref().filter(|m| m.video) else {
            return;
        };
        let i = m.timeline.frame(self.pos, m.fps);
        let t = m.timeline.start(
            if k == K::Comma {
                i.saturating_sub(1)
            } else {
                i + 1
            },
            m.fps,
        );
        self.playing = false;
        self.audio.pause();
        if t < m.duration() {
            self.seek(t);
        }
    }
    fn loop_key(&mut self, k: K) {
        match k {
            K::LeftBracket | K::RightBracket if self.media.as_ref().is_some_and(|m| m.live) => {
                self.msg = "Live streams cannot loop".into();
            }
            K::LeftBracket if self.media.is_some() => {
                self.marks = [Some(self.pos), None];
                self.msg = format!("Loop start {:.3}s", self.pos);
            }
            K::RightBracket if self.media.is_some() => {
                let a = self.marks[0].unwrap_or(0.);
                if self.pos > a + 0.001 {
                    self.marks = [Some(a), Some(self.pos)];
                    self.msg = format!("Repeat {:.3} – {:.3}s", a, self.pos);
                    self.seek(a)
                } else {
                    self.msg = "Set the end after the loop start".into()
                }
            }
            K::Backslash => {
                self.marks = [None; 2];
                self.msg = "Loop cleared".into();
            }

            _ => (),
        }
    }
    fn chapter_key(&mut self, k: K) {
        let Some(m) = &self.media else { return };
        let c = &m.chapters;
        let i = if k == K::PageUp {
            c.partition_point(|(t, _)| *t < self.pos - 0.15)
                .saturating_sub(1)
        } else {
            c.partition_point(|(t, _)| *t <= self.pos + 0.001)
        };
        if let Some((t, _)) = c.get(i) {
            self.seek(*t);
        }
    }

    fn toggle_playback(&mut self) {
        if self.play_manual_slide() {
            return;
        }
        if self.stopped && self.media.is_none() && !self.list.is_empty() {
            self.start(self.idx, false);
            return;
        }
        if self.media.is_none() && !self.loader.busy() {
            return;
        }
        self.stopped = false;
        let ended = |m: &Playback| !m.live && self.pos >= m.duration();
        if !self.playing && self.media.as_ref().is_some_and(ended) {
            self.seek(0.);
        }
        self.playing = !self.playing;
        if !self.playing {
            self.audio.pause();
            self.remember()
        }
    }

    fn presentation_key(&mut self, k: K) {
        match k {
            K::D => {
                self.ui.adaptive.cycle();
                self.ui.picture.reset_frame();
                self.ui.generation = self.ui.generation.wrapping_add(1);
                self.msg = format!("Deinterlace · {}", self.ui.adaptive.name());
            }
            K::C => {
                self.keep_caption();
                self.cc = !self.cc;
            }
            K::G => self.delay -= 0.1,
            K::H => self.delay += 0.1,
            K::Up | K::Down | K::M => {
                self.volume = if k == K::M {
                    if self.volume == 0. { 0.8 } else { 0. }
                } else {
                    let volume = self.volume + if k == K::Up { 0.05 } else { -0.05 };
                    // Steps meet 0, 100 and 150 % exactly.
                    ((volume * 100.).round() / 100.).clamp(0., LOUDEST)
                }
            }
            K::Minus | K::Equals => {
                self.speed =
                    (self.speed + if k == K::Minus { -0.25 } else { 0.25 }).clamp(0.25, 3.);
                self.seek(self.pos)
            }
            _ => (),
        }
    }
}
