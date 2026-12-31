//! Build temporal and spatial motion candidates in decoding order.

use super::*;

const PAIRS: [(usize, usize); 12] = [
    (0, 1),
    (1, 0),
    (0, 2),
    (2, 0),
    (1, 2),
    (2, 1),
    (0, 3),
    (3, 0),
    (1, 3),
    (3, 1),
    (2, 3),
    (3, 2),
];
impl Worker<'_> {
    pub(super) fn neighbour(&self, p: &Part, x: isize, y: isize) -> Option<Motion> {
        let (cx, cy, n) = p.cb;
        if x < 0 || y < 0 {
            return None;
        }
        let (ux, uy) = (x as usize, y as usize);
        let inside = (cx..cx + n).contains(&ux) && (cy..cy + n).contains(&uy);
        let known = if inside {
            // The third quarter follows the second one.
            !(2 * p.w == n && 2 * p.h == n && p.index == 1 && p.y + p.h <= uy && p.x + p.w > ux)
        } else {
            self.known(p.x, p.y, x, y)
        };
        let m = known.then(|| self.pic.motion.all()[self.pic.cell(ux, uy)])?;
        m.inter().then_some(m)
    }

    fn temporal_side(&self, m: Motion, list: usize, from: usize) -> usize {
        if m.refs[0] < 0 {
            1
        } else if m.refs[1] < 0 {
            0
        } else if self.forward {
            list
        } else {
            1 - from
        }
    }
    fn collocated(
        &self,
        (source, current): (&Reference, &Reference),
        (list, from): (usize, usize),
        (x, y): (usize, usize),
    ) -> Option<Vector> {
        let (x, y) = (x & !15, y & !15);
        let cell = source.pic.cell(x, y);
        if cell >= source.pic.motion.len() {
            return None;
        }
        source.pic.rows.wait((y >> source.pic.ctb) + 1);
        let m = *source.pic.motion.get(cell);
        m.inter().then_some(())?;
        let side = self.temporal_side(m, list, from);
        let slice = source.pic.slice_at(x, y)?;
        let (poc, long) = slice.refs[side][m.refs[side] as usize];
        if long != current.long {
            return None;
        }
        let (a, b) = (
            source.pic.poc.wrapping_sub(poc),
            self.h.poc.wrapping_sub(current.pic.poc),
        );
        Some(if long || a == b {
            m.v[side]
        } else {
            m.v[side].scale(a, b)
        })
    }
    pub(super) fn temporal(&self, p: &Part, list: usize, index: usize) -> Option<Vector> {
        let (from, i) = self.h.col?;
        let source = self.refs[from].get(i)?;
        let current = self.refs[list].get(index)?;
        let read = |x, y| self.collocated((source, current), (list, from), (x, y));
        let (x, y) = (p.x + p.w, p.y + p.h);
        let near = p.y >> self.s.ctb == y >> self.s.ctb && x < self.s.w && y < self.s.h;
        near.then(|| read(x, y))
            .flatten()
            .or_else(|| read(p.x + p.w / 2, p.y + p.h / 2))
    }

    fn temporal_candidate(&self, p: &Part, both: bool) -> Option<Motion> {
        self.h.col?;
        let mut m = Motion::INTRA;
        for i in 0..if both { 2 } else { 1 } {
            if let Some(v) = self.temporal(p, i, 0) {
                m.v[i] = v;
                m.refs[i] = 0
            }
        }

        m.inter().then_some(m)
    }

    fn combined(&self, list: &mut [Motion; 6], mut n: usize, index: usize) -> usize {
        let base = n;
        for (a, b) in PAIRS.into_iter().take(base * (base - 1)) {
            let (p, q) = (list[a], list[b]);
            if p.refs[0] < 0 || q.refs[1] < 0 {
                continue;
            }
            if self.count(0, p.refs[0]) != self.count(1, q.refs[1]) || p.v[0] != q.v[1] {
                let m = Motion {
                    v: [p.v[0], q.v[1]],
                    refs: [p.refs[0], q.refs[1]],
                };
                list[n] = m;
                n += 1;
                if n > index {
                    return n;
                }
                if n == self.h.merge {
                    break;
                }
            }
        }
        n
    }
    fn zero_candidate(&self, both: bool, i: usize) -> Motion {
        let refs = if both {
            self.h.count[0].min(self.h.count[1])
        } else {
            self.h.count[0]
        };
        let i = if i < refs { i as i8 } else { 0 };
        Motion {
            v: Default::default(),
            refs: [i, if both { i } else { -1 }],
        }
    }

    pub(super) fn merge(&self, part: &Part, index: usize) -> Motion {
        let mut p = *part;
        let level = self.p.parallel;
        if level > 2 && p.cb.2 == 8 {
            (p.x, p.y, p.w, p.h) = (p.cb.0, p.cb.1, 8, 8);
            p.index = 0;
            p.mode = 0
        }
        let mut list = [Motion::INTRA; 6];
        let mut n = self.spatial_candidates(&p, index, &mut list);
        if n > index {
            return list[index];
        }
        let both = self.h.kind == 0;
        if let Some(m) = self.temporal_candidate(&p, both) {
            if n == index {
                return m;
            }
            list[n] = m;
            n += 1;
        }
        if both && n > 1 && n < self.h.merge {
            n = self.combined(&mut list, n, index);
            if n > index {
                return list[index];
            }
        }
        self.zero_candidate(both, index - n)
    }
    fn merge_neighbour(&self, p: &Part, nx: isize, ny: isize) -> Option<Motion> {
        let (x, y) = (p.x as isize, p.y as isize);
        let level = self.p.parallel;
        if x >> level == nx >> level && y >> level == ny >> level {
            return None;
        }
        self.neighbour(p, nx, ny)
    }
    fn spatial_candidates(&self, p: &Part, index: usize, list: &mut [Motion; 6]) -> usize {
        let mut n = 0;
        let limit = index.min(3);
        self.visit_spatial(p, |candidate| {
            let Some(m) = candidate else {
                return false;
            };
            list[n] = m;
            n += 1;
            n > limit
        });
        n
    }
    fn visit_spatial(&self, p: &Part, mut push: impl FnMut(Option<Motion>) -> bool) {
        let (x, y, w, h) = (p.x as isize, p.y as isize, p.w as isize, p.h as isize);
        let get = |nx, ny| self.merge_neighbour(p, nx, ny);
        let second = p.index == 1;
        let a1 = (!(second && matches!(p.mode, 2 | 6 | 7)))
            .then(|| get(x - 1, y + h - 1))
            .flatten();
        if push(a1) {
            return;
        }
        let b1 = (!(second && matches!(p.mode, 1 | 4 | 5)))
            .then(|| get(x + w - 1, y - 1))
            .flatten();
        if push(b1.filter(|_| b1 != a1)) {
            return;
        }
        let b0 = get(x + w, y - 1);
        if push(b0.filter(|_| b0 != b1)) {
            return;
        }
        let a0 = get(x - 1, y + h);
        if push(a0.filter(|_| a0 != a1)) {
            return;
        }
        let b2 = get(x - 1, y - 1);
        push(b2.filter(|_| b2 != a1 && b2 != b1));
    }
}
