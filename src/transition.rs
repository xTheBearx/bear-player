// Preload one successor. Its PCM window moves with the mix cursor, while
// the SDL queue and the active stream remain undisturbed until handoff.
use super::*;
use bear_player::surround::Full;
#[derive(Default)]
pub struct Next {
    loader: engine::Loader,
    target: Option<(usize, PathBuf)>,
    media: Option<Playback>,
    mixed: f64,
    pub ready: bool,
}
impl Next {
    fn targets(&self, index: usize, path: &std::path::Path) -> bool {
        self.target
            .as_ref()
            .is_some_and(|(i, p)| *i == index && p == path)
    }
    pub fn cancel(&mut self) {
        self.loader.cancel();
        self.target = None;
        self.media = None;
        self.mixed = 0.;
        self.ready = false;
    }
    pub fn mix(&mut self, x: Full, wide: bool, fade: (f64, f64), step: f64) -> Full {
        let (remaining, seconds) = fade;
        if seconds <= 0. || remaining > seconds || !self.ready {
            return x;
        }
        let Some(m) = &self.media else { return x };
        let length = seconds.min(m.duration() * 0.5);
        if remaining > length {
            return x;
        }
        let Some(other) = m.channels((self.mixed * m.source.rate as f64) as usize, wide) else {
            return x;
        };
        self.mixed += step;
        let factor = (self.mixed / (remaining + self.mixed)).clamp(0., 1.) as f32;
        std::array::from_fn(|i| x[i] + (other[i] - x[i]) * factor)
    }
}
impl Player {
    #[cfg(test)]
    pub fn next_ready(&self) -> bool {
        self.next.ready
    }
    fn preload_blocked(&self, m: &Playback) -> bool {
        self.repeat
            || self.ui.shuffle
            || self.marks[1].is_some()
            || self.speed != 1.
            || self.sound.delay != 0
            || m.source.video
            || !m.source.audio
            || self.loader.busy()
            || m.duration() - self.pos > self.fade as f64 + 8.
    }
    fn preload_index(&self) -> Option<usize> {
        let m = self.media.as_ref()?;
        if self.preload_blocked(m) {
            return None;
        }
        if self.idx + 1 < self.list.len() {
            Some(self.idx + 1)
        } else {
            self.ui.repeat_all.then_some(0)
        }
    }
    pub fn preload(&mut self) {
        let Some(index) = self.preload_index().filter(|&i| i < self.list.len()) else {
            self.next.cancel();
            return;
        };
        let n = &mut self.next;
        let path = &self.list[index];
        if !n.targets(index, path) {
            n.cancel();
            n.target = Some((index, path.clone()));
            n.loader.open(path.clone(), 0, false);
        }
        if let Some((Ok(media), _, _)) = n.loader.poll()
            && media.source.audio
            && !media.source.video
        {
            n.media = Some(media);
        }
        if let Some(media) = &mut n.media {
            // The mixed tail can still be waiting in SDL at handoff. Keep
            // one output queue of history, even during long fades.
            let lead = QUEUE_FRAMES as f64 / self.audio.spec().freq as f64;
            n.ready = media
                .poll_retaining(n.mixed, (n.mixed - lead).max(0.))
                .unwrap_or(false);
        }
    }
    pub fn promote(&mut self) {
        let Some(media) = self.next.media.take() else {
            return;
        };
        let Some((idx, _)) = self.next.target.take() else {
            return;
        };
        self.idx = idx;
        self.head = self.next.mixed;
        self.pos = (self.head - self.queued() as f64 / self.audio.spec().freq as f64).max(0.);
        self.loader.adopt_details(&mut self.next.loader);
        self.sound.set_track(media.replay);
        self.media = Some(media);
        self.next.cancel();
        self.reset_track();
        self.cues.clear();
        self.ui.captions.clear();
        self.marks = [None; 2];
        self.msg.clear();
        self.tracks(false);
        self.ui.behind = true;
    }
}

#[cfg(test)]
fn write_pair(p: &mut Player, dir: &std::path::Path) {
    let size = 12 * 48000u32 * 2;
    let mut wave = b"RIFF".to_vec();
    wave.extend((36 + size).to_le_bytes());
    wave.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wave.extend(48000u32.to_le_bytes());
    wave.extend(96000u32.to_le_bytes());
    wave.extend(b"\x02\0\x10\0data");
    wave.extend(size.to_le_bytes());
    wave.resize(44 + size as usize, 17);
    p.list = vec![dir.join("first.wav"), dir.join("second.wav")];
    for path in &p.list {
        fs::write(path, &wave).unwrap();
    }
}
#[cfg(test)]
// Simulate a drained device between ticks. Leave the final queue intact
// at promotion so the audible clock trails the mixed audio.
fn advance(p: &mut Player, until: f64) {
    let start = Instant::now();
    while p.pos < until {
        p.audio.clear();
        p.tick(0.01).unwrap();
        assert!(p.playing && p.idx == 1);
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "stuck at {}",
            p.pos
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[cfg(test)]
fn wait_for_handoff(p: &mut Player, fade: u8, lead: f64) {
    let start = Instant::now();
    while p.idx == 0 {
        p.preload();
        if let Some(m) = &p.next.media
            && p.next.ready
        {
            let first = ((p.next.mixed - lead).max(0.) * m.source.rate as f64) as usize;
            assert!(m.sample(first).is_some());
            assert!(m.bytes() <= 48000 * 8, "more than a second of PCM retained");
            // Give the preloader time to keep up with the simulated clock.
            if m.sample(((p.next.mixed + lead) * m.source.rate as f64) as usize)
                .is_some()
            {
                p.audio.clear();
                p.tick(0.01).unwrap();
            }
        }
        assert!(start.elapsed() < Duration::from_secs(5), "fade {fade}");
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[cfg(test)]
fn exercise_fade(p: &mut Player, fade: u8, lead: f64) {
    p.fade = fade;
    p.start(0, false);
    assert!(p.loader.details().is_none());
    p.wait_ready();
    let cancelled = p.ui.analysis.begin();
    p.seek(12. - fade as f64 - 0.25);
    p.wait_ready();
    wait_for_handoff(p, fade, lead);
    assert!(cancelled.load(std::sync::atomic::Ordering::Relaxed));
    let info = p.loader.details().unwrap();
    assert_eq!(info.get("File", "Name"), Some("second.wav"));
    assert!((p.head - fade as f64).abs() < 0.001);
    assert!(p.pos <= p.head && p.head - p.pos <= lead + 1e-9);
    let m = p.media.as_ref().unwrap();
    assert!(m.sample((p.pos * m.source.rate as f64) as usize).is_some());
    if fade > 0 {
        assert!(m.origin() > 0, "old PCM should be discarded");
        assert!(p.head - p.pos + 1e-9 >= p.queued() as f64 / p.audio.spec().freq as f64);
    }
}
#[cfg(test)]
pub fn exercise(p: &mut Player) {
    let dir = tempfile::tempdir().unwrap();
    let lead = QUEUE_FRAMES as f64 / p.audio.spec().freq as f64;
    write_pair(p, dir.path());
    for fade in [0, 1, 3, 5] {
        exercise_fade(p, fade, lead);
        advance(p, fade as f64 + 3.);
    }
    // The transport must reject either loop marker before changing state.
    p.media.as_mut().unwrap().source.live = true;
    for key in [K::RightBracket, K::LeftBracket, K::RightBracket] {
        p.key(key);
        assert_eq!(p.marks, [None; 2]);
        advance(p, p.pos + 0.25);
    }
    p.stop();
    p.list.clear();
    p.idx = 0;
    p.fade = 0;
    p.ui = Default::default();
}
