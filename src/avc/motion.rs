// Motion vector prediction, direct modes and motion compensation,
// ITU-T H.264 sections 8.4.1 and 8.4.2.
use super::{
    frame::*,
    inter,
    sample::Sample,
    slice::{Mix, Ref, Slice, cell},
};

mod compensate;
mod direct;

fn order(poc: [i32; 2], side: u8) -> i32 {
    match side {
        1 => poc[0],
        2 => poc[1],
        _ => poc[0].min(poc[1]),
    }
}
type Timings = [Vec<(i32, bool)>; 2];
fn factor(now: i32, a: i32, b: i32) -> i32 {
    let clip = |a: i32, b: i32| a.wrapping_sub(b).clamp(-128, 127);
    let (tb, td) = (clip(now, a), clip(b, a));
    let tx = (16384 + (td / 2).abs()) / td;
    ((tb * tx + 32) >> 6).clamp(-1024, 1023)
}
fn implicit_weights(row: &mut [i16; 32], now: i32, (a, long): (i32, bool), others: &[(i32, bool)]) {
    for (j, &(b, other)) in others.iter().enumerate().take(32) {
        if !long && !other && a != b {
            let w = factor(now, a, b) >> 2;
            if (-64..=128).contains(&w) {
                row[j] = w as i16
            }
        }
    }
}
impl<P: Sample> Slice<'_, '_, P> {
    /// Entry of a reference list as used by the current macroblock. Field
    /// macroblocks of a frame address the fields of every entry.
    #[inline(always)]
    fn picture(&self, l: usize, r: i8) -> (usize, u8) {
        if self.mbaff && self.s.field {
            let own = (self.s.y % 2) as i8;
            (r as usize / 2, 1 << (own ^ (r & 1)))
        } else {
            let r = r as usize;
            (r, self.i.refs[l][r].side)
        }
    }
    /// Index of the tables for frame, top field and bottom field blocks.
    fn table(&self) -> usize {
        if self.mbaff && self.s.field {
            1 + self.s.y % 2
        } else {
            0
        }
    }
    /// Precompute temporal scale factors and implicit weights.
    pub fn distances(&mut self) {
        let h = self.i.header;
        let modes = if self.mbaff { 3 } else { 1 };
        if self.i.pps.bipred == 2 {
            self.implicit = vec![[[32; 32]; 32]; modes]
        }
        for mode in 0..modes {
            let lists = self.reference_times(mode);
            let now = if mode == 0 {
                order(self.i.poc, h.side)
            } else {
                self.i.poc[mode - 1]
            };
            self.set_scales(mode, now, &lists);
        }
    }
    fn reference_times(&self, mode: usize) -> Timings {
        std::array::from_fn(|l| {
            let list = &self.i.refs[l];
            if mode == 0 {
                return list
                    .iter()
                    .map(|r| (order(r.poc, r.side), r.long))
                    .collect();
            }
            list.iter()
                .flat_map(|r| {
                    let own = mode - 1;
                    [(r.poc[own], r.long), (r.poc[1 - own], r.long)]
                })
                .collect()
        })
    }
    fn set_scales(&mut self, mode: usize, now: i32, lists: &Timings) {
        for (i, &(a, long)) in lists[0].iter().enumerate().take(32) {
            if let Some(&(b, _)) = lists[1].first()
                && !long
                && a != b
            {
                self.scales[mode][i] = factor(now, a, b)
            }
            if self.i.pps.bipred != 2 {
                continue;
            }
            implicit_weights(&mut self.implicit[mode][i], now, (a, long), &lists[1]);
        }
    }
    /// Reference and vector of a block in a neighbouring macroblock.
    fn outer(&self, l: usize, mb: usize, x: usize, y: usize) -> (i8, Vector) {
        let r = self.motion.refs[l][mb][y / 2 * 2 + x / 2];
        if r < 0 {
            return (-1, [0; 2]);
        }
        let mut v = self.motion.vectors[l][mb][y * 4 + x];
        if self.mbaff {
            let far = self.motion.kind[mb] & FIELD != 0;
            if far && !self.s.field {
                v[1] = v[1].wrapping_mul(2);
                return (r >> 1, v);
            }
            if !far && self.s.field {
                v[1] /= 2;
                return (r * 2, v);
            }
        }
        (r, v)
    }
    /// Load the motion around the macroblock for the first `lists` lists.
    pub fn borders(&mut self, lists: usize) {
        let s = self.s;
        for l in 0..lists {
            let set = |c: &mut super::slice::Cache, at: usize, (r, v): (i8, Vector)| {
                c.refs[l][at] = r;
                c.vectors[l][at] = v
            };
            let none = (-2, [0; 2]);
            let v = s.corner.map_or(none, |m| self.outer(l, m, 3, s.corner_row));
            set(&mut self.c, 3, v);
            let v = s.right.map_or(none, |m| self.outer(l, m, 0, 3));
            set(&mut self.c, 8, v);
            for x in 0..4 {
                let v = s.top.map_or(none, |m| self.outer(l, m, x, 3));
                set(&mut self.c, 4 + x, v)
            }
            for y in 0..4 {
                let v = s.left.map_or(none, |m| {
                    let (i, row) = s.beside(y, 4);
                    self.outer(l, m[i], 3, row)
                });
                set(&mut self.c, cell(0, y) - 1, v)
            }
            if !self.i.pps.cabac || self.kind & SKIP != 0 {
                continue;
            }
            self.border_diffs(l);
        }
    }
    fn border_diffs(&mut self, l: usize) {
        let s = self.s;
        let grid = &self.grid.diffs[l];
        let load = |mb: usize, x: usize, y: usize| {
            let mut d = grid[mb][y * 4 + x];
            if self.mbaff {
                let far = self.motion.kind[mb] & FIELD != 0;
                if far && !s.field {
                    d[1] = d[1].saturating_mul(2)
                } else if !far && s.field {
                    d[1] /= 2
                }
            }
            d
        };
        for x in 0..4 {
            self.c.diffs[l][4 + x] = s.top.map_or([0; 2], |m| load(m, x, 3))
        }
        for y in 0..4 {
            self.c.diffs[l][cell(0, y) - 1] = s.left.map_or([0; 2], |m| {
                let (i, row) = s.beside(y, 4);
                load(m[i], 3, row)
            })
        }
    }
    /// Store the motion of the macroblock for later neighbours.
    pub fn keep(&mut self, lists: usize) {
        let at = self.s.at;
        self.motion.kind[at] = self.kind;
        for l in 0..lists {
            let c = &self.c;
            self.motion.refs[l][at] =
                [cell(0, 0), cell(2, 0), cell(0, 2), cell(2, 2)].map(|i| c.refs[l][i]);
            let out = &mut self.motion.vectors[l][at];
            for y in 0..4 {
                out[y * 4..y * 4 + 4].copy_from_slice(&c.vectors[l][cell(0, y)..cell(4, y)])
            }
            if self.i.pps.cabac && self.kind & SKIP == 0 {
                let out = &mut self.grid.diffs[l][at];
                for y in 0..4 {
                    out[y * 4..y * 4 + 4].copy_from_slice(&c.diffs[l][cell(0, y)..cell(4, y)])
                }
            }
        }
        if lists == 1 {
            self.motion.refs[1][at] = [-1; 4]
        }
    }

    fn has_above_right(x: usize, y: usize, w: usize) -> bool {
        y == 0 || x + w < 4 && (y % 2 == 0 || x + w != 2)
    }
    /// Third neighbour of a partition: above right, else above left.
    fn third(&self, l: usize, x: usize, y: usize, w: usize) -> (i8, Vector) {
        let c = &self.c;
        let at = cell(x, y);
        if Self::has_above_right(x, y, w) {
            let i = at - 8 + w;
            if c.refs[l][i] != -2 {
                return (c.refs[l][i], c.vectors[l][i]);
            }
        }
        if x == 0 && y > 0 && self.s.mix != Mix::Same {
            // The sample above left belongs to the other field or frame.
            if let Some(m) = self.s.left {
                let line = 4 * y - 1;
                let (i, line) = match self.s.mix {
                    Mix::BesideField => (1, (line + self.s.y % 2 * 16) / 2),
                    _ => (line / 8, line * 2 % 16),
                };
                return self.outer(l, m[i], 3, line / 4);
            }
        }
        (c.refs[l][at - 9], c.vectors[l][at - 9])
    }
    /// Predicted vector of a partition. Shapes 1 and 2 are 16x8 and 8x16.
    pub fn predict(&self, l: usize, [x, y, w, _]: [u8; 4], shape: usize, r: i8) -> Vector {
        let (x, y, w) = (x as usize, y as usize, w as usize);
        let c = &self.c;
        let at = cell(x, y);
        let a = (c.refs[l][at - 1], c.vectors[l][at - 1]);
        let b = (c.refs[l][at - 8], c.vectors[l][at - 8]);
        match shape {
            1 if y == 0 && b.0 == r => return b.1,
            1 if y > 0 && a.0 == r => return a.1,
            2 if x == 0 && a.0 == r => return a.1,
            _ => (),
        }
        let d = self.third(l, x, y, w);
        if shape == 2 && x > 0 && d.0 == r {
            return d.1;
        }
        median(a, b, d, r)
    }
    /// Motion of a skipped P macroblock.
    pub fn skip_vector(&mut self) {
        let c = &self.c;
        let (a, b) = (c.refs[0][11], c.refs[0][4]);
        let still = |i: usize| c.refs[0][i] == 0 && c.vectors[0][i] == [0; 2];
        let v = if a == -2 || b == -2 || still(11) || still(4) {
            [0; 2]
        } else {
            self.predict(0, [0, 0, 4, 4], 0, 0)
        };
        self.whole([0, -1], [v, [0; 2]])
    }
    /// One motion for the whole macroblock.
    fn whole(&mut self, refs: [i8; 2], vectors: [Vector; 2]) {
        for l in 0..2 {
            for y in 0..4 {
                self.c.refs[l][cell(0, y)..cell(4, y)].fill(refs[l]);
                self.c.vectors[l][cell(0, y)..cell(4, y)].fill(vectors[l])
            }
        }
        self.parts[0] = [0, 0, 4, 4];
        self.part_count = 1
    }
}
/// Median prediction, section 8.4.1.3.
fn median(a: (i8, Vector), b: (i8, Vector), c: (i8, Vector), r: i8) -> Vector {
    let same = [a.0 == r, b.0 == r, c.0 == r];
    match same {
        [true, false, false] => return a.1,
        [false, true, false] => return b.1,
        [false, false, true] => return c.1,
        _ => (),
    }
    if b.0 == -2 && c.0 == -2 && a.0 != -2 {
        return a.1;
    }
    std::array::from_fn(|i| {
        let (a, b, c) = (a.1[i], b.1[i], c.1[i]);
        a.min(b).max(a.max(b).min(c))
    })
}

#[test]
fn temporal_weights_skip_long_term_equal_and_out_of_range_references() {
    let mut row = [32; 32];
    let refs = [
        (20, false),
        (0, false),
        (20, true),
        (1, false),
        (-20, false),
    ];
    implicit_weights(&mut row, 5, (0, false), &refs);
    assert_eq!(row[..5], [16, 32, 32, 32, -16]);
    let mut row = [32; 32];
    implicit_weights(&mut row, 5, (0, true), &refs);
    assert_eq!(row, [32; 32]);
}
