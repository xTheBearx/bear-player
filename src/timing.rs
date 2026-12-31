// Display time is independent of decode order. Keep one immutable timestamp
// table shared by the demuxer, scheduler and decode worker.
use std::sync::Arc;
/// Shared picture presentation times in seconds. An empty table uses the
/// supplied frame rate for constant-rate timing.
#[derive(Clone, Default)]
pub struct Timeline {
    starts: Arc<[f64]>,
    end: f64,
}
impl Timeline {
    #[doc(hidden)]
    pub fn display_times(&self) -> (&[f64], f64) {
        (&self.starts, self.end)
    }
    #[doc(hidden)]
    pub fn from_display_times(starts: Vec<f64>, end: f64) -> Option<Self> {
        if !end.is_finite()
            || end < 0.
            || starts.iter().any(|t| !t.is_finite() || *t < 0. || *t > end)
            || starts.windows(2).any(|w| w[0] > w[1])
        {
            return None;
        }
        Some(Self::new(starts, end))
    }
    /// Rising start times and the end of the last picture.
    pub(crate) fn new(starts: Vec<f64>, end: f64) -> Self {
        Self {
            starts: starts.into(),
            end,
        }
    }
    /// Find the last picture starting at or before `time` in seconds, or zero
    /// before the first. The constant-rate fallback uses `fps` and has no
    /// frame-count limit.
    pub fn frame(&self, time: f64, fps: f64) -> usize {
        if self.starts.is_empty() {
            return (time * fps + 1e-8).floor() as usize;
        }
        self.starts
            .partition_point(|&p| p <= time)
            .saturating_sub(1)
    }
    /// Return a zero-based picture's start in seconds, using a positive `fps`
    /// for constant-rate timing. An index beyond a populated table returns
    /// positive infinity.
    pub fn start(&self, index: usize, fps: f64) -> f64 {
        if self.starts.is_empty() {
            index as f64 / fps
        } else {
            self.starts.get(index).copied().unwrap_or(f64::INFINITY)
        }
    }
    /// Return the known end in seconds or divide the frame count by the
    /// supplied positive frame rate when no timestamps are present.
    pub fn duration(&self, count: usize, fps: f64) -> f64 {
        if self.starts.is_empty() {
            count as f64 / fps
        } else {
            self.end
        }
    }
    pub(crate) fn ordered(pts: Vec<f64>, tail: f64) -> Option<(Self, Vec<usize>)> {
        if pts.is_empty() || !tail.is_finite() || tail <= 0. || pts.iter().any(|t| !t.is_finite()) {
            return None;
        }
        let mut order: Vec<usize> = (0..pts.len()).collect();
        order.sort_unstable_by(|&a, &b| pts[a].total_cmp(&pts[b]));
        let mut display = vec![0; pts.len()];
        let offset = pts[order[0]];
        let mut starts = Vec::with_capacity(pts.len());
        for (rank, i) in order.into_iter().enumerate() {
            let t = pts[i] - offset;
            if starts.last().is_some_and(|&p| t <= p) {
                return None;
            }
            starts.push(t);
            display[i] = rank;
        }
        let end = starts.last()? + tail;
        Some((
            Self {
                starts: starts.into(),
                end,
            },
            display,
        ))
    }
}
#[test]
fn reordering_and_variable_durations() {
    let (timeline, order) = Timeline::ordered(vec![1., 1.1, 1.04], 0.06).unwrap();
    assert_eq!(order, [0, 2, 1]);
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    assert!(near(timeline.starts[1], 0.04) && near(timeline.starts[2], 0.1));
    assert_eq!(timeline.frame(0.099, 25.), 1);
    assert_eq!(timeline.frame(0.101, 25.), 2);
    assert!(near(timeline.duration(3, 25.), 0.16));
    assert!(Timeline::ordered(vec![0., 0.], 1.).is_none());
}
