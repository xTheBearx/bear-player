//! Build temporal and spatial motion candidates in decoding order.

use super::*;

impl Worker<'_> {
    pub(super) fn neighbour(&self, p: &Part, x: isize, y: isize) -> Option<Motion> {
        let (cx, cy, n) = p.cb;
        if x < 0 || y < 0 {
            return None;
        }
        let (ux, uy) = (x as usize, y as usize);
        let inside = ux >= cx && uy >= cy && ux < cx + n && uy < cy + n;
        let known = if inside {
            // The third quarter follows the second one.
            !(2 * p.w == n && 2 * p.h == n && p.index == 1 && p.y + p.h <= uy && p.x + p.w > ux)
        } else {
            self.known(p.x, p.y, x, y)
        };
        let m = known.then(|| self.pic.motion.all()[self.pic.cell(ux, uy)])?;
        m.inter().then_some(m)
    }
    pub(super) fn temporal(&self, p: &Part, list: usize, index: usize) -> Option<Vector> {
        let (from, i) = self.h.col?;
        let source = self.refs[from].get(i)?;
        let current = self.refs[list].get(index)?;
        let read = |x: usize, y: usize| -> Option<Vector> {
            let (x, y) = (x & !15, y & !15);
            let cell = source.pic.cell(x, y);
            if cell >= source.pic.motion.len() {
                return None;
            }
            source.pic.rows.wait((y >> source.pic.ctb) + 1);
            let m = *source.pic.motion.get(cell);
            if !m.inter() {
                return None;
            }
            let side = if m.refs[0] < 0 {
                1
            } else if m.refs[1] < 0 {
                0
            } else if self.forward {
                list
            } else {
                1 - from
            };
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
        };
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
            let base = n;
            for (a, b) in [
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
            ]
            .into_iter()
            .take(base * (base - 1))
            {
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
                        return m;
                    }
                    if n == self.h.merge {
                        break;
                    }
                }
            }
        }
        let refs = if both {
            self.h.count[0].min(self.h.count[1])
        } else {
            self.h.count[0]
        };
        let i = index - n;
        let i = if i < refs { i as i8 } else { 0 };
        Motion {
            v: Default::default(),
            refs: [i, if both { i } else { -1 }],
        }
    }

    fn spatial_candidates(&self, p: &Part, index: usize, list: &mut [Motion; 6]) -> usize {
        let level = self.p.parallel;
        let (x, y, w, h) = (p.x as isize, p.y as isize, p.w as isize, p.h as isize);
        let get = |nx: isize, ny: isize| {
            if x >> level == nx >> level && y >> level == ny >> level {
                return None;
            }
            self.neighbour(p, nx, ny)
        };
        let second = p.index == 1;

        let mut n = 0;
        let mut push = |m: Motion| {
            list[n] = m;
            n += 1;
            n > index
        };
        let a1 = if second && matches!(p.mode, 2 | 6 | 7) {
            None
        } else {
            get(x - 1, y + h - 1)
        };
        if let Some(m) = a1
            && push(m)
        {
            return index + 1;
        }
        let b1 = if second && matches!(p.mode, 1 | 4 | 5) {
            None
        } else {
            get(x + w - 1, y - 1)
        };

        if let Some(m) = b1.filter(|_| b1 != a1)
            && push(m)
        {
            return index + 1;
        }
        let b0 = get(x + w, y - 1);
        if let Some(m) = b0.filter(|_| b0 != b1)
            && push(m)
        {
            return index + 1;
        }
        let a0 = get(x - 1, y + h);
        if let Some(m) = a0.filter(|_| a0 != a1)
            && push(m)
        {
            return index + 1;
        }
        if n < 4
            && let Some(m) = get(x - 1, y - 1)
            && Some(m) != a1
            && Some(m) != b1
        {
            list[n] = m;
            n += 1;
        }
        n
    }
}
