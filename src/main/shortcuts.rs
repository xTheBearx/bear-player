//! Playback, queue navigation and audio shortcuts.
use super::*;

fn adjusted_volume(current: f32, key: K) -> f32 {
    if key == K::M {
        return if current == 0. { 0.8 } else { 0. };
    }
    let volume = current + if key == K::Up { 0.05 } else { -0.05 };
    // Steps meet 0, 100 and 150 % exactly.
    ((volume * 100.).round() / 100.).clamp(0., LOUDEST)
}

#[test]
fn volume_keys_reach_exact_limits_and_restore_the_default_after_mute() {
    let mut level = 0.;
    for _ in 0..20 {
        level = adjusted_volume(level, K::Up);
    }
    assert_eq!(level, 1.);
    for _ in 0..12 {
        level = adjusted_volume(level, K::Up);
    }
    assert_eq!(level, LOUDEST);
    assert_eq!(adjusted_volume(level, K::M), 0.);
    assert_eq!(adjusted_volume(0., K::Down), 0.);
    assert_eq!(adjusted_volume(0., K::M), 0.8);
}

impl Player {
    pub(super) fn key(&mut self, k: K) {
        match k {
            K::Comma | K::Period => self.step_picture(k),
            K::LeftBracket | K::RightBracket | K::Backslash => self.loop_key(k),
            K::PageUp | K::PageDown => self.chapter_key(k),
            K::Space => self.toggle_playback(),
            K::S => self.stop(),
            K::Left => self.seek(self.pos - 5.),
            K::Right => self.seek(self.pos + 5.),

            _ => self.navigation_shortcut(k),
        }
    }

    fn navigation_shortcut(&mut self, k: K) {
        match k {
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
        let Some(m) = self.media.as_ref().filter(|m| m.source.video) else {
            return;
        };
        let i = m.timeline.frame(self.pos, m.source.fps);
        let t = m.timeline.start(
            if k == K::Comma {
                i.saturating_sub(1)
            } else {
                i + 1
            },
            m.source.fps,
        );
        self.playing = false;
        self.audio.pause();
        if t < m.duration() {
            self.seek(t);
        }
    }
    fn loop_key(&mut self, k: K) {
        match k {
            K::LeftBracket | K::RightBracket
                if self.media.as_ref().is_some_and(|m| m.source.live) =>
            {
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
        let c = &m.source.chapters;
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
        let ended = |m: &Playback| !m.source.live && self.pos >= m.duration();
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
            K::F3 => self.diagnostics = !self.diagnostics,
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
            K::Up | K::Down | K::M => self.volume = adjusted_volume(self.volume, k),
            K::Minus | K::Equals => {
                self.speed =
                    (self.speed + if k == K::Minus { -0.25 } else { 0.25 }).clamp(0.25, 3.);
                self.seek(self.pos)
            }
            _ => (),
        }
    }
}
