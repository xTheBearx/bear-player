//! Vector prediction and reconstruction for field pictures.

use super::*;

impl Work<'_> {
    pub(super) fn difference(&self, b: &mut Bits, code: usize) -> Option<Vector> {
        const BITS: [usize; 6] = [0, 2, 3, 4, 5, 8];
        const BASE: [i32; 6] = [0, 1, 3, 7, 15, 31];
        let half = usize::from(self.p.halfpel);
        let mut d = [0; 2];
        // The last code says that a block has no vector.
        if code > 35 {
            return None;
        }
        for (i, d) in d.iter_mut().enumerate() {
            let part = if i == 0 { code % 6 } else { code / 6 };
            let value = if code == 35 {
                b.get(WIDTHS[self.p.range][i] - half)? as i32
            } else if part == 0 {
                0
            } else {
                let extra = b.get(BITS[part] - if part == 5 { half } else { 0 })? as i32;
                let v = BASE[part] + (extra >> 1);
                if extra & 1 == 0 { v } else { -v }
            };
            *d = value << half;
        }
        Some(d)
    }
    // One of interlaced pictures, sections 10.3.5.4.2 and 10.5.4.3. The
    // second result asks for the less likely reference field.
    pub(super) fn delta(&self, b: &mut Bits) -> Option<(Vector, bool)> {
        let p = self.p;
        let widths = WIDTHS[p.range];
        let (code, last) = if p.two {
            (CODES.double[p.vectors].read(b)?, 125)
        } else {
            (CODES.single[p.vectors].read(b)?, 71)
        };
        let mut flip = false;
        let mut d = [0; 2];
        if code == last {
            d = [b.get(widths[0])? as i32, b.get(widths[1])? as i32];
            if p.two {
                flip = d[1] & 1 != 0;
                d[1] = (d[1] + 1) >> 1
            }
        } else {
            let mut row = (code + 1) / 9;
            if p.two {
                flip = row & 1 != 0;
                row >>= 1
            }
            for (axis, n) in [(0, (code + 1) % 9), (1, row)] {
                if n > 0 {
                    let extra = p.extend >> axis & 1;
                    let bits = b.get(n + extra)? as i32;
                    let v = (1 << (n - 1 + extra)) - extra as i32 + (bits >> 1);
                    d[axis] = if bits & 1 == 0 { v } else { -v }
                }
            }
        }
        if p.halfpel {
            d = d.map(|v| 2 * v)
        }
        Some((d, flip))
    }
    // Entries of the neighbours above, to the left and above to the side,
    // figures 115 and 116.
    pub(super) fn neighbours(&self, k: usize, j: usize, split: bool) -> [Option<usize>; 3] {
        let w = self.mw;
        let i = 4 * k;
        let (x, y) = (k % w, k / w);
        let up = (y > self.top).then(|| i.wrapping_sub(4 * w));
        let left = (x > 0).then(|| i - 4);
        let right = x + 1 == w;
        match (j, split) {
            (0, false) => {
                let side = up.filter(|_| w > 1).map(|u| {
                    if !right {
                        u + 6
                    } else if self.p.field() {
                        u - 2
                    } else {
                        u - 1
                    }
                });
                [up.map(|u| u + 2), left.map(|l| l + 1), side]
            }
            (0, true) => [
                up.map(|u| u + 2),
                left.map(|l| l + 1),
                up.map(|u| if x == 0 { u + 3 } else { u - 1 }),
            ],
            (1, _) => [
                up.map(|u| u + 3),
                Some(i),
                up.map(|u| if right { u + 2 } else { u + 6 }),
            ],
            (2, _) => [Some(i), left.map(|l| l + 3), Some(i + 1)],
            _ => [Some(i + 1), Some(i + 2), Some(i)],
        }
    }
    // Scale a vector which refers to the other field, tables 113 to 115.
    pub(super) fn scale(&self, v: i32, axis: usize, same: bool, dir: usize) -> i32 {
        const FIRST: [[i32; 7]; 4] = [
            [128, 512, 219, 32, 8, 37, 10],
            [192, 341, 236, 48, 12, 20, 5],
            [213, 307, 242, 53, 13, 14, 4],
            [224, 293, 245, 56, 14, 11, 3],
        ];
        const SECOND: [[i32; 7]; 4] = [
            [128, 512, 219, 32, 8, 37, 10],
            [64, 1024, 204, 16, 4, 52, 13],
            [43, 1536, 200, 11, 3, 56, 14],
            [32, 2048, 198, 8, 2, 58, 15],
        ];
        const BACKWARD: [[i32; 7]; 4] = [
            [171, 384, 230, 43, 11, 26, 7],
            [205, 320, 239, 51, 13, 17, 4],
            [219, 299, 244, 55, 14, 12, 3],
            [228, 288, 246, 57, 14, 10, 3],
        ];
        let p = self.p;
        let half = u32::from(p.halfpel);
        let v = v >> half;
        let distance = p.distances[dir].min(3);
        // The first field of a B picture reverses both roles for the future.
        let backward = p.kind == B && !p.second && dir == 1;
        let t = if backward {
            BACKWARD
        } else if (dir == 1) != p.second {
            SECOND
        } else {
            FIRST
        }[distance];
        if same == backward {
            return ((v * t[0]) >> 8) << half;
        }
        let scaled = if v.abs() > [255, 63][axis] {
            v
        } else if v.abs() < t[3 + axis] {
            (v * t[1]) >> 8
        } else {
            ((v * t[2]) >> 8) + if v < 0 { -t[5 + axis] } else { t[5 + axis] }
        };
        let limit = 1 << (WIDTHS[p.range][axis] - 1 - axis);
        let bias = i32::from(axis == 1 && p.bottom && !same);
        scaled.clamp(bias - limit, limit - 1 + bias) << half
    }
    // Predict and store a vector of a field, section 10.3.5.4.3, for one
    // block or for all four.
    fn field_vector(
        &mut self,
        b: &mut Bits,
        (k, j): (usize, usize),
        split: bool,
        dir: usize,
        (delta, flip): (Vector, bool),
    ) -> Option<()> {
        let p = self.p;
        let [a, c, d] = self
            .neighbours(k, j, split)
            .map(|i| i.and_then(|i| Some((self.mv[dir][i], self.same[dir][i]?))));
        let same = if p.two {
            let near = [a, c, d].iter().flatten().filter(|v| v.1).count();
            let far = [a, c, d].iter().flatten().count() - near;
            (near > far) != flip
        } else {
            p.same
        };
        let scaled = |v: Option<(Vector, bool)>| {
            v.map(|(v, s)| {
                if s == same {
                    v
                } else {
                    [
                        self.scale(v[0], 0, same, dir),
                        self.scale(v[1], 1, same, dir),
                    ]
                }
            })
        };
        let (a, c, d) = (scaled(a), scaled(c), scaled(d));
        let mut v = match (a, c, d) {
            (None, None, None) => [0; 2],
            (Some(v), None, None) | (None, Some(v), None) | (None, None, Some(v)) => v,
            _ => {
                let [a, c, d] = [a, c, d].map(Option::unwrap_or_default);
                [median(a[0], c[0], d[0]), median(a[1], c[1], d[1])]
            }
        };
        if p.kind == P
            && let (Some(a), Some(c)) = (a, c)
            && [a, c]
                .iter()
                .any(|n| (v[0] - n[0]).abs() + (v[1] - n[1]).abs() > 32)
        {
            v = if b.flag()? { a } else { c }
        }
        let widths = WIDTHS[p.range];
        // Half sample vectors have the same range in their own unit.
        let half = usize::from(p.halfpel);
        let bias = i32::from(!same && p.bottom) << half;
        let i = 4 * k + j;
        let end = if split { i + 1 } else { i + 4 };
        let v = [
            wrap(v[0] + delta[0], 1 << (widths[0] - 1) << half),
            wrap(
                v[1] + delta[1] - bias,
                1 << (widths[1] - 1 - usize::from(p.two)) << half,
            ) + bias,
        ];
        self.mv[dir][i..end].fill(v);
        self.same[dir][i..end].fill(Some(same));
        Some(())
    }
    pub(super) fn residuals(
        &mut self,
        b: &mut Bits,
        k: usize,
        q: usize,
        mask: usize,
    ) -> Option<()> {
        for j in 0..6 {
            if mask & (32 >> j) != 0 {
                self.residual(b, k, j, q)?
            }
        }
        Some(())
    }
    pub(super) fn direct(&self, v: i32, dir: usize) -> i32 {
        let scale = self.p.fraction - 256 * dir as i32;
        if self.p.halfpel {
            2 * ((v * scale + 255) >> 9)
        } else {
            (v * scale + 128) >> 8
        }
    }
    // Use the corresponding field of the next anchor, or a line pair from a frame.
    fn direct_field(&mut self, k: usize) -> Option<()> {
        let own = usize::from(self.p.bottom);
        let next = self.refs[1]?;
        let (v, same) = match next.fields[own].get(k) {
            Some(&v) => v,
            // The other anchor consists of a frame.
            None => {
                let k =
                    (k / self.mw * 2).min(next.motion.len() / self.mw - 1) * self.mw + k % self.mw;
                (next.motion[k][0], true)
            }
        };
        for dir in 0..2 {
            let v = v.map(|v| self.direct(v, dir));
            self.mv[dir][4 * k..4 * k + 4].fill(v);
            self.same[dir][4 * k..4 * k + 4].fill(Some(same))
        }
        Some(())
    }
    pub(super) fn field_block(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        let modes = if p.mixed {
            &CODES.field_mixed
        } else {
            &CODES.field_one
        };
        let mode = modes[p.modes].read(b)?;
        if mode < 2 {
            let q = self.quantizer(b, k)?;
            let ac = b.flag()?;
            let mask = if mode == 1 {
                CODES.pattern[p.pattern].read(b)?
            } else {
                0
            };
            return self.intra_all(b, k, q, mask, ac);
        }
        let split = mode >= 6;
        let coded = matches!(mode, 4 | 5 | 7);
        // Predictions by direction.
        let mut used = [true, false];
        let mut both = false;
        let mut direct = false;
        if p.kind == B && !Self::flag(&p.kinds, b, k)? {
            used = [false, true];
            if !split {
                match table(b)? {
                    0 => (),
                    1 => {
                        direct = true;
                        used = [true; 2]
                    }
                    _ => {
                        used = [true; 2];
                        both = b.flag()?
                    }
                }
            }
        }
        let zero = ([0; 2], false);
        if direct {
            self.direct_field(k)?;
        } else if split {
            let mask = CODES.quad[p.fours].read(b)?;
            let dir = usize::from(!used[0]);
            for j in 0..4 {
                let d = if mask & (8 >> j) != 0 {
                    self.delta(b)?
                } else {
                    zero
                };
                self.field_vector(b, (k, j), true, dir, d)?
            }
            if p.kind == B {
                self.field_vector(b, (k, 0), false, 1 - dir, zero)?
            }
        } else {
            let mut d = [zero; 2];
            let dir = usize::from(!used[0]);
            if mode & 1 != 0 {
                d[dir] = self.delta(b)?
            }
            if both {
                d[1] = self.delta(b)?
            }
            for (dir, d) in d.into_iter().enumerate() {
                if dir == 0 || p.kind == B {
                    self.field_vector(b, (k, 0), false, dir, d)?
                }
            }
        }
        self.finish(b, k, used, split, coded)
    }
    // Prediction and residual of a macroblock without intra blocks in
    // progressive pictures and fields, and what the filter needs.
    fn finish(
        &mut self,
        b: &mut Bits,
        k: usize,
        used: [bool; 2],
        split: bool,
        coded: bool,
    ) -> Option<()> {
        let p = self.p;
        let mut out = [[0; 256]; 3];
        for dir in 0..2 {
            if used[dir] {
                self.compensate(k, dir, split, &mut out, dir == 1 && used[0])?
            }
        }
        self.put(k, &out);
        self.note(k);
        if coded {
            let mask = CODES.pattern[p.pattern].read(b)?;
            let q = self.quantizer(b, k)?;
            self.first_shape(b)?;
            self.residuals(b, k, q, mask)?
        }
        Some(())
    }
    // Remember the motion of a macroblock of a P picture.
    pub(super) fn note(&mut self, k: usize) {
        if self.p.kind != P {
            return;
        }
        let (v, same) = self.dominant(0, k);
        self.motion[k] = if self.p.field() {
            [v, [i32::from(!same); 2]]
        } else {
            [v; 2]
        };
        for j in 0..6 {
            let (x, y) = self.cell(k, j);
            let (plane, cols) = if j < 4 {
                (0, 2 * self.mw)
            } else {
                (j - 3, self.mw)
            };
            let (vector, same) = if j < 4 {
                (
                    self.mv[0][4 * k + j],
                    self.same[0][4 * k + j].unwrap_or(true),
                )
            } else {
                (v.map(halve), same)
            };
            let e = &mut self.edges[plane][y * cols + x];
            e.vector = vector.map(|v| v as i16);
            e.same = same
        }
    }
}
