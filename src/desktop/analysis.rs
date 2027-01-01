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
const NAMES: [&str; 5] = ["Default", "Movies", "Music", "Audiobooks", "Photos"];

#[derive(Clone, Copy)]
pub(super) enum Change {
    Wave,
    Align,
    Undo,
}

impl Analysis {
    pub(super) fn busy(&self) -> bool {
        self.work.is_some()
    }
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

    pub(super) fn options(&self, kind: choices::Kind) -> choices::List {
        use choices::{Kind::*, List};
        match kind {
            Profile => List::new(kind, "Resume profile", self.profile, NAMES),
            Skip => List::new(kind, "Skip", self.mode, MODES),
            Gap => {
                let labels = TIMES.map(|v| format!("{v} s"));
                List::new(kind, "Minimum gap", self.threshold, labels)
            }
            _ => unreachable!("not a timeline choice"),
        }
    }

    pub(super) fn choose(&mut self, kind: choices::Kind, i: usize) {
        use choices::Kind::*;
        match kind {
            Profile => {
                self.profile = i;
                return;
            }
            Skip => self.mode = i,
            Gap => self.threshold = i,
            _ => unreachable!("not a timeline choice"),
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
        use choices::Kind::*;
        let row = |kind| self.options(kind).parent();
        let mut items = vec![row(Profile)];
        let name = if self.work.is_some() {
            "Cancel waveform analysis"
        } else if self.bins.is_empty() {
            "Analyze waveform and black frames"
        } else {
            "Clear waveform"
        };
        items.push((name.into(), Action::Analyze(Change::Wave), false));
        if !self.bins.is_empty() {
            items.push(row(Skip));
            items.push(row(Gap));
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
        let ok = matches!(&value, Ok(Ok(_)));
        let text = match value {
            Ok(Ok(bins)) => {
                a.peaks = meter::peaks(&bins);
                a.bins = bins;
                "Analysis ready · Playback has gap controls".into()
            }
            Ok(Err(e)) => e,
            Err(_) => "Analysis stopped".into(),
        };
        self.note_result(ok, text);
    }

    pub(super) fn can_analyze(&self, change: Change) -> bool {
        let analysis = &self.ui.analysis;
        match change {
            Change::Wave => {
                analysis.busy() || !analysis.bins.is_empty() || self.can_scan_waveform()
            }
            Change::Align => !analysis.bins.is_empty() && !self.cues.is_empty(),
            Change::Undo => analysis.original.is_some(),
        }
    }

    fn can_scan_waveform(&self) -> bool {
        self.list.get(self.idx).is_some_and(|path| {
            !bear_player::network::remote(path)
                && !matches!(extension(path).as_str(), "dvd" | "ifo")
                && self
                    .media
                    .as_ref()
                    .is_some_and(|m| !m.source.live && !m.source.still)
        })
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
        if !self.can_scan_waveform() {
            self.msg = "Choose a seekable local audio or video file".into();
            return;
        }
        let a = &mut self.ui.analysis;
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
        match change {
            Wave => self.waveform(),
            Align => self.align_audio(),
            Undo => {
                if let Some(value) = self.ui.analysis.original.take() {
                    self.delay = value;
                }
            }
        }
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

#[test]
fn direct_gap_choices_recompute_the_skip_ranges() {
    use choices::Kind::*;
    let mut a = Analysis::default();
    a.bins.resize(6 * HZ, Bin::default());
    a.bins.last_mut().unwrap().peak = 255;
    a.choose(Skip, 1);
    assert!(a.end(0.).is_some());
    a.choose(Gap, 2);
    assert_eq!(a.end(0.), None);
    a.choose(Gap, 1);
    assert!(a.end(0.).is_some());
    a.choose(Skip, 0);
    assert_eq!(a.end(0.), None);
}
