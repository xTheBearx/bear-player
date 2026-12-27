// Display time is independent of decode order. Keep one immutable timestamp
// table shared by the demuxer, scheduler and decode worker.
use crate::be;
use std::sync::Arc;
#[derive(Clone, Default)]
pub struct Timeline {
    starts: Arc<[f64]>,
    end: f64,
}
impl Timeline {
    pub fn frame(&self, time: f64, fps: f64) -> usize {
        if self.starts.is_empty() {
            return (time * fps + 1e-8).floor() as usize;
        }
        self.starts
            .partition_point(|&p| p <= time)
            .saturating_sub(1)
    }
    pub fn start(&self, index: usize, fps: f64) -> f64 {
        if self.starts.is_empty() {
            index as f64 / fps
        } else {
            self.starts.get(index).copied().unwrap_or(f64::INFINITY)
        }
    }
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
    pub(crate) fn mp4(
        stts: &[u8],
        ctts: Option<&[u8]>,
        count: usize,
        scale: usize,
    ) -> Option<(Self, Vec<usize>)> {
        if scale == 0 || count == 0 {
            return None;
        }
        let mut ticks = Vec::with_capacity(count);
        let mut t = 0i64;
        let mut delta = 0;
        for i in 0..be(stts, 4)? {
            let n = be(stts, 8 + 8 * i)?;
            delta = be(stts, 12 + 8 * i)? as i64;
            if delta == 0 && n == 1 && ticks.len() + 1 == count && ticks.len() >= 2 {
                delta = ticks.windows(2).map(|p| p[1] - p[0]).min()?;
            }
            if n == 0 || delta == 0 || n > count - ticks.len() {
                return None;
            }
            for _ in 0..n {
                ticks.push(t);
                t += delta
            }
        }
        if ticks.len() != count {
            return None;
        }
        if let Some(offsets) = ctts {
            let mut base = 0;
            for i in 0..be(offsets, 4)? {
                let n = be(offsets, 8 + i * 8)?;
                let value = be(offsets, 12 + i * 8)?;
                let shift = match offsets[0] {
                    0 => value as i64,
                    1 => value as i32 as i64,
                    _ => return None,
                };
                if n == 0 || n > count - base {
                    return None;
                }
                for v in &mut ticks[base..base + n] {
                    *v += shift
                }
                base += n;
            }
            if base != count {
                return None;
            }
        }
        let scale = scale as f64;
        let (mut result, order) = Self::ordered(
            ticks.iter().map(|&t| t as f64 / scale).collect(),
            delta as f64 / scale,
        )?;
        if t as f64 / scale > *result.starts.last()? {
            result.end = t as f64 / scale
        }
        Some((result, order))
    }
}
#[test]
fn signed_reordering_and_variable_durations() {
    let words = |v: &[i32]| v.iter().flat_map(|x| x.to_be_bytes()).collect::<Vec<_>>();
    let stts = words(&[0, 2, 2, 40, 1, 80]);
    let ctts = words(&[1 << 24, 3, 1, 0, 1, 60, 1, -40]);
    let (timeline, order) = Timeline::mp4(&stts, Some(&ctts), 3, 1000).unwrap();
    assert_eq!(order, [0, 2, 1]);
    assert_eq!(&*timeline.starts, &[0., 0.04, 0.1]);
    assert_eq!(timeline.frame(0.099, 25.), 1);
    assert_eq!(timeline.frame(0.1, 25.), 2);
    assert_eq!(timeline.duration(3, 25.), 0.16);
    assert!(Timeline::mp4(&stts, Some(&ctts[..20]), 3, 1000).is_none());
    assert!(Timeline::mp4(&stts, None, 2, 1000).is_none());
}
