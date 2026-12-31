//! Explicit local timeline analysis. Workers never mutate desktop state.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread::JoinHandle;
mod meter;
use meter::{Bin, HZ};

#[derive(Default)]
pub(crate) struct Analysis {
    work: Option<JoinHandle<Result<Vec<Bin>, String>>>,
    cancel: Arc<AtomicBool>,
    track: usize,
    bins: Vec<Bin>,
    peaks: Vec<u8>,
    ranges: Vec<(usize, usize)>,
    mode: usize,
    threshold: usize,
    profile: usize,
    original: Option<f64>,
}

impl Drop for Analysis {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

const MODES: [&str; 3] = ["Off", "Silence", "Black video"];
const TIMES: [usize; 3] = [2, 5, 10];
const NAMES: &[&str] = &["Default", "Movies", "Music", "Audiobooks", "Photos"];

#[derive(Clone, Copy)]
pub(super) enum Change {
    Wave,
    Mode,
    Minimum,
    Align,
    Undo,
    Profile,
}

impl Analysis {
    pub(crate) fn begin(&mut self) -> Arc<AtomicBool> {
        self.cancel = Arc::default();
        self.cancel.clone()
    }

    pub(crate) fn reset(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.bins.clear();
        self.ranges.clear();
        self.peaks.clear();
        self.mode = 0;
        self.original = None;
    }

    pub(super) fn resume(&self, saved: f64) -> f64 {
        match self.profile {
            1 => (saved - 5.).max(0.),
            2 | 4 => 0.,
            3 => (saved - 10.).max(0.),
            _ => saved,
        }
    }

    fn next_mode(&mut self, m: Option<&Playback>) {
        self.mode = (self.mode + 1) % 3;
        if let Some(m) = m {
            if !m.audio && self.mode == 1 {
                self.mode = 2;
            }
            if !m.video && self.mode == 2 {
                self.mode = 0;
            }
        }
        self.update();
    }

    fn update(&mut self) {
        let minimum = TIMES[self.threshold] * HZ;
        self.ranges = meter::quiet(&self.bins, self.mode, minimum);
    }

    fn end(&self, pos: f64) -> Option<f64> {
        let index = (pos * HZ as f64).round() as usize;
        let j = self.ranges.partition_point(|&(_, end)| end <= index);
        let &(start, end) = self.ranges.get(j)?;
        (start <= index && index + 3 < end).then_some(end as f64 / HZ as f64)
    }

    pub(super) fn bars(&self, c: &mut WindowCanvas, area: Rect, col: Color) {
        let n = self.peaks.len();
        if n == 0 {
            return;
        }
        let w = area.width() as usize;
        for i in 0..w {
            let height = (self.peaks[i * n / w] as f64 / 255.).sqrt() * 10.;
            let h = height.ceil() as i32;
            if h > 0 {
                let x = area.x() + i as i32;
                fill(c, Rect::new(x, area.y() - h, 1, 2 * h as u32), col);
            }
        }
    }

    pub(super) fn rows(&self) -> Vec<(String, Action, bool)> {
        use Change::*;
        let mut items = vec![];
        let mut add = |s: String, k| items.push((s, Action::Analyze(k), false));
        add(
            format!("Resume profile    {}", NAMES[self.profile]),
            Profile,
        );
        let name = if self.work.is_some() {
            "Cancel waveform analysis"
        } else if self.bins.is_empty() {
            "Analyze waveform and black frames"
        } else {
            "Clear waveform"
        };
        add(name.into(), Wave);
        if !self.bins.is_empty() {
            add(format!("Skip    {}", MODES[self.mode]), Mode);
            add(
                format!("Minimum gap    {} s", TIMES[self.threshold]),
                Minimum,
            );
        }
        items
    }
}

impl Player {
    pub(super) fn analysis_tick(&mut self) {
        let a = &mut self.ui.analysis;
        if a.track != self.ui.audio_index {
            a.reset();
            a.track = self.ui.audio_index;
        }
        if a.work.as_ref().is_none_or(|v| !v.is_finished()) {
            return;
        }
        let value = a.work.take().unwrap().join();
        if a.cancel.load(Ordering::Relaxed) {
            return;
        }
        self.msg = match value {
            Ok(Ok(bins)) => {
                a.peaks = meter::peaks(&bins);
                a.bins = bins;
                "Analysis ready · Playback has gap controls".into()
            }
            Ok(Err(e)) => e,
            Err(_) => "Analysis stopped".into(),
        };
    }

    fn waveform(&mut self) {
        let a = &mut self.ui.analysis;
        if a.work.is_some() || !a.bins.is_empty() {
            a.reset();
            self.msg = "Analysis cleared".into();
            return;
        }
        let Some(path) = self.list.get(self.idx).cloned() else {
            return;
        };
        if bear_player::network::remote(&path)
            || self.media.as_ref().is_none_or(|m| m.live || m.still)
            || matches!(extension(&path).as_str(), "dvd" | "ifo")
        {
            self.msg = "Choose a seekable local audio or video file".into();
            return;
        }
        let stop = a.begin();
        let track = self.ui.audio_index;
        a.track = track;
        let task = move || meter::scan(path, track, stop);
        a.work = std::thread::Builder::new().spawn(task).ok();
        self.msg = if a.work.is_some() {
            "Analyzing timeline…"
        } else {
            "Cannot start analysis"
        }
        .into();
    }

    pub(super) fn analysis_change(&mut self, change: Change) {
        use Change::*;
        let a = &mut self.ui.analysis;
        match change {
            Wave => return self.waveform(),
            Profile => a.profile = (a.profile + 1) % NAMES.len(),
            Mode => a.next_mode(self.media.as_ref()),
            Minimum => {
                a.threshold = (a.threshold + 1) % TIMES.len();
                a.update();
            }
            Align => return self.align_audio(),
            Undo => {
                if let Some(value) = a.original.take() {
                    self.delay = value;
                }
                return;
            }
        }
        self.ui.menu = Some(Menu::Play);
    }

    fn align_audio(&mut self) {
        let a = &mut self.ui.analysis;
        if a.bins.is_empty() {
            self.msg = "Run waveform analysis from Playback first".into();
            return;
        }
        let rate = self.ui.sub.rate();
        let guess = meter::align(&a.bins, &self.cues, (rate, self.delay));
        if let Some(value) = guess {
            a.original.get_or_insert(self.delay);
            self.delay = value;
            self.ui.sub.anchor = None;
            self.msg = format!("Delay {value:+.2} s · Undo in Captions");
        } else {
            self.msg = "No clear timing match · use manual sync".into();
        }
    }

    pub(crate) fn skip_gap(&mut self) {
        if self.playing
            && !self.loader.busy()
            && self.marks == [None, None]
            && let Some(to) = self.ui.analysis.end(self.pos)
        {
            self.seek(to);
        }
    }
}

#[test]
fn skip_boundaries_and_profile_offsets() {
    let mut a = Analysis::default();
    a.ranges.push((50, 200));
    assert_eq!(a.end(0.), None);
    assert_eq!(a.end(1.), Some(4.));
    assert_eq!(a.end(4.), None);
    for (i, t) in [20., 15., 0., 10., 0.].into_iter().enumerate() {
        a.profile = i;
        assert_eq!(a.resume(20.), t);
    }
    a.reset();
    assert_eq!(a.end(1.), None);
}
