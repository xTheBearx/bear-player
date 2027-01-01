//! Find missing intervals on the selected picture or sound clock.
use super::*;

#[derive(Default)]
struct Gaps {
    end: f64,
    intervals: Vec<(f64, f64)>,
}

impl Gaps {
    fn add(&mut self, a: f64, b: f64) {
        match self.intervals.last_mut() {
            Some(p) if a - p.1 < 0.05 => p.1 = p.1.max(b),
            _ => self.intervals.push((a, b)),
        }
    }

    fn video(&mut self, v: &View, t: &Track, fps: f64, origin: f64) {
        let times = times(t, fps);
        let mut order: Vec<usize> = (0..times.len()).collect();
        order.sort_by(|&a, &b| times[a].total_cmp(&times[b]));
        let step = 1. / fps;
        for i in order {
            let at = times[i] - origin;
            if v.lost[i] {
                self.add(self.end.min(at), at + step)
            } else {
                // Pictures may be far apart, unless data is known to be lost.
                let least: f64 = if t.packets[i].broken { 0.2 } else { 1. };
                if at - self.end > least.max(4. * step) {
                    self.add(self.end, at)
                }
            }
            self.end = self.end.max(at + step)
        }
    }

    fn audio(&mut self, a: &Ear, t: &Track, holes: &Holes, rate: u32) {
        for (i, p) in t.packets.iter().enumerate() {
            let at = a.starts[i] as f64 / rate as f64;
            let stop = at + a.counts[i] as f64 / rate as f64;
            if t.joined.is_none() && holes.hit(p.range()) {
                self.add(self.end.min(at), stop)
            } else if at - self.end > 0.5 {
                self.add(self.end, at)
            }
            self.end = self.end.max(stop)
        }
    }

    fn finish(mut self, total: f64, damaged: bool) -> Vec<(f64, f64)> {
        if total - self.end > if damaged { 0.2 } else { 1. } {
            self.add(self.end, total)
        }
        // A frame here and there is no loss.
        self.intervals.retain(|r| r.1 - r.0 > 0.05);
        self.intervals
    }
}

impl Movie {
    pub(super) fn gaps(&self, m: &Media) -> Vec<(f64, f64)> {
        let mut gaps = Gaps::default();
        let layout = &self.layout;
        if let Some(v) = &self.video {
            gaps.video(v, &layout.tracks[v.track], m.fps, self.origin);
        } else if let Some(a) = &self.audio {
            gaps.audio(a, &layout.tracks[a.track], &layout.holes, m.rate);
        }
        gaps.finish(self.duration(m), layout.damaged)
    }
}

#[test]
fn merge_nearby_intervals_and_ignore_single_frame_losses() {
    let mut gaps = Gaps::default();
    gaps.add(1., 1.1);
    gaps.add(1.12, 1.5);
    gaps.add(2., 2.03);
    gaps.end = 3.;
    assert_eq!(gaps.finish(3.4, true), [(1., 1.5), (3., 3.4)]);
}
