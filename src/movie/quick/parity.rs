//! Compare whole and partial playback with deterministic seeks and delayed indexing.
use super::*;

use comparison::{count_frames, picture_sum, sample_offset};

struct Reference<'a> {
    whole: &'a mut Media,
    film: Timeline,
    count: usize,
    heard: bool,
    fps: f64,
    rate: f64,
    end: f64,
    slack: i64,
    waits: bool,
}

struct Run {
    late: Option<usize>,
    held: Option<Receiver<Box<Media>>>,
}

impl<'a> Reference<'a> {
    fn new(whole: &'a mut Media, path: &Path) -> Self {
        let (count, heard) = count_frames(whole);
        let film = whole.timeline.clone();
        let (fps, rate, end) = (whole.fps, whole.rate as f64, whole.duration());
        // Bytes tell the time in an AVI file, and some of them are no sound.
        let slack = if path.extension().is_some_and(|e| e == "avi") {
            30
        } else {
            900
        };
        // Some films need the rest for a jump.
        let waits = std::env::var_os("BEAR_WAITS").is_some();

        Self {
            whole,
            film,
            count,
            heard,
            fps,
            rate,
            end,
            slack,
            waits,
        }
    }

    fn run(&mut self, m: &mut Media, late: Option<usize>, random: &mut impl FnMut(usize) -> usize) {
        let (end, waits) = (self.end, self.waits);
        assert!(m.partly(), "not opened by a part");
        assert!(
            // It is an estimate if the time stamps are no guide.
            (m.duration() - end).abs() < if waits { end / 2. } else { 0.2 },
            "{} instead of {end}",
            m.duration()
        );
        let facts = late.and_then(|_| m.read_rest(Arc::default()));
        let facts = facts.map(|rx| rx.recv().unwrap());
        // Hold it back until its time has come.
        let held = m.late().take();
        if let Some(f) = &facts {
            assert_eq!(f.duration, end);
            assert_eq!(f.captions, self.whole.subtitle_tracks())
        }

        let mut run = Run { late, held };
        let mut times = vec![0.];
        times.extend((0..7).map(|_| self.film.start(random(self.count), self.fps)));
        times.push(self.film.start(self.count - 20, self.fps));
        for (n, time) in times.into_iter().enumerate() {
            self.seek(m, &mut run, n, time);
        }
        assert!(waits || m.partly() == late.is_none());
    }

    fn seek(&mut self, m: &mut Media, run: &mut Run, n: usize, time: f64) {
        let late = run.late;
        m.reach(time).unwrap();
        let mut frame = m.timeline.frame(time, self.fps);
        let mut real = self.film.frame(time, self.fps);
        let mut sample = (time * self.rate) as usize;
        for i in 0..if n == 0 { 400 } else { 90 } {
            if late.is_some_and(|l| i == l && n == 3) && m.partly() {
                *m.late() = run.held.take()
            }
            let moved = m.follow(frame, sample).unwrap();
            frame = frame.checked_add_signed(moved).unwrap();

            self.compare_picture(m, frame, real, (late, n, i));
            sample = self.compare_samples(m, sample, real, (late, n));
            (frame, real) = (frame + 1, real + 1);
            if real == self.count {
                break;
            }
        }
    }

    fn compare_picture(
        &mut self,
        m: &mut Media,
        frame: usize,
        real: usize,
        (late, n, i): (Option<usize>, usize, usize),
    ) {
        let place = (
            self.film.start(real, self.fps),
            m.timeline.start(frame, self.fps),
        );
        assert!(
            (place.0 - place.1).abs() < 1e-4,
            "{late:?} {n} {i} {place:?}"
        );
        m.prepare(frame).unwrap();
        self.whole.prepare(real).unwrap();
        assert!(
            picture_sum(&m.frames[0]) == picture_sum(&self.whole.frames[0]),
            "picture {real} for {late:?} in run {n} after {i}"
        );
    }

    fn compare_samples(
        &mut self,
        m: &mut Media,
        mut sample: usize,
        real: usize,
        (late, n): (Option<usize>, usize),
    ) -> usize {
        let next = ((self.film.start(real + 1, self.fps).min(self.end)) * self.rate) as usize;
        let mut wrong = 0f32;
        let off = sample_offset(m, self.whole, sample as i64);
        assert!(
            off.abs() <= self.rate as i64 / self.slack,
            "sound is {off} off"
        );
        while self.heard && sample < next {
            // The times in the file are rounded.
            let near = (sample as i64 + off).max(0) as usize;
            let (a, b) = (m.sample(sample).unwrap(), self.whole.sample(near).unwrap());
            wrong = wrong.max((a[0] - b[0]).abs());
            sample += 1
        }
        sample = sample.max(next);
        assert!(
            wrong < 0.01,
            "sound at {real} for {late:?} in run {n}: {wrong}"
        );

        sample
    }
}

pub(super) fn exercise() {
    let path = PathBuf::from(std::env::var_os("BEAR_FILM").unwrap());
    let mut whole = Media::playback(&path).unwrap();
    whole.enable_recovery();

    let mut reference = Reference::new(&mut whole, &path);
    let mut seed = 11u64;
    let mut random = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 33) as usize % n
    };
    // Never, at once, and after some pictures the rest is known.
    for late in [None, Some(0), Some(9), Some(70)] {
        let mut m = Media::soon(&path, 0, 0).unwrap();
        m.enable_recovery();
        if std::env::var_os("BEAR_LATE").is_some() {
            assert!(!m.partly() && m.audio_tracks() == 1);
            return;
        }

        reference.run(&mut m, late, &mut random);
    }
}
