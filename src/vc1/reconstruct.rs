//! Inverse transforms, macroblock reconstruction and error concealment.

use super::*;

// One line of the inverse transform, tables 71 and 72 of section 8.1.3.11.
fn eight(x: [i32; 8], round: i32, shift: u32, lower: i32) -> [i32; 8] {
    let (a, b) = (12 * (x[0] + x[4]) + round, 12 * (x[0] - x[4]) + round);
    let (c, d) = (16 * x[2] + 6 * x[6], 6 * x[2] - 16 * x[6]);
    let even = [a + c, b + d, b - d, a - c];
    let odd = [
        16 * x[1] + 15 * x[3] + 9 * x[5] + 4 * x[7],
        15 * x[1] - 4 * x[3] - 16 * x[5] - 9 * x[7],
        9 * x[1] - 16 * x[3] + 4 * x[5] + 15 * x[7],
        4 * x[1] - 9 * x[3] + 15 * x[5] - 16 * x[7],
    ];
    let mut y = [0; 8];
    for i in 0..4 {
        y[i] = (even[i] + odd[i]) >> shift;
        y[7 - i] = (even[i] - odd[i] + lower) >> shift
    }
    y
}
fn four(x: [i32; 4], round: i32, shift: u32) -> [i32; 4] {
    let (a, b) = (17 * (x[0] + x[2]) + round, 17 * (x[0] - x[2]) + round);
    let (c, d) = (22 * x[1] + 10 * x[3], 10 * x[1] - 22 * x[3]);
    [a + c, b + d, b - d, a - c].map(|v| v >> shift)
}
// The coefficients of a `w` by `h` block are packed.
pub(super) fn inverse(a: &mut [i32; 64], w: usize, h: usize) {
    for row in a.chunks_exact_mut(w).take(h) {
        if w == 8 {
            let y = eight(std::array::from_fn(|i| row[i]), 4, 3, 0);
            row.copy_from_slice(&y)
        } else {
            let y = four(std::array::from_fn(|i| row[i]), 4, 3);
            row.copy_from_slice(&y)
        }
    }
    for x in 0..w {
        if h == 8 {
            let y = eight(std::array::from_fn(|i| a[i * w + x]), 64, 7, 1);
            for (i, v) in y.into_iter().enumerate() {
                a[i * w + x] = v
            }
        } else {
            let y = four(std::array::from_fn(|i| a[i * w + x]), 64, 7);
            for (i, v) in y.into_iter().enumerate() {
                a[i * w + x] = v
            }
        }
    }
}
type Flags = Option<Vec<bool>>;
type Half<'a> = &'a dyn Fn(usize) -> i32;
impl Work<'_> {
    pub(super) fn flag(plane: &Flags, b: &mut Bits, k: usize) -> Option<bool> {
        match plane {
            Some(v) => v.get(k).copied(),
            None => b.flag(),
        }
    }
    pub(super) fn quantizer(&self, b: &mut Bits, k: usize) -> Option<usize> {
        let (x, y) = (k % self.mw, k / self.mw);
        self.quant.block(b, self.p.q, x, y, self.mw, self.mh)
    }
    pub(super) fn half(&self, q: usize) -> i32 {
        let explicit = matches!(self.quant, QuantMap::Explicit);
        i32::from(self.p.half && q == self.p.q && !explicit)
    }
    pub(super) fn put(&mut self, k: usize, out: &Block) {
        let (x, y) = (k % self.mw, k / self.mw);
        for (plane, block) in out.iter().enumerate() {
            let n = if plane == 0 { 16 } else { 8 };
            let stride = self.frame.strides[plane];
            let line = stride * self.step;
            let start = self.offset * stride + n * (y * line + x);
            let (rows, _) = block.as_chunks::<16>();
            for (i, row) in rows.iter().take(n).enumerate() {
                let dest = &mut self.frame.planes[plane][start + i * line..];
                dest[..n].copy_from_slice(&row[..n])
            }
        }
    }
    pub(super) fn conceal(&mut self, k: usize) {
        self.intra[k] = 0;
        self.fields[k] = false;
        self.paired[k] = false;
        for dir in 0..2 {
            self.mv[dir][4 * k..4 * k + 4].fill([0; 2]);
            self.same[dir][4 * k..4 * k + 4].fill(Some(true))
        }
        let mut out = [[128; 256]; 3];
        let dir = usize::from(self.refs[0].is_none());
        let _ = self.compensate(k, dir, false, &mut out, false);
        self.put(k, &out);
        // Nothing is left to smooth.
        for j in 0..6 {
            let (plane, start, line) = self.place(k, j);
            if !self.wide[plane].is_empty() {
                for i in 0..8 {
                    self.wide[plane][start + i * line..][..8].fill(i16::MIN)
                }
            }
        }
    }
    pub(super) fn macroblock(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        if matches!(p.kind, I | BI) {
            return self.independent(b, k);
        }
        match (p.kind, p.interlaced, p.field()) {
            (_, true, _) => self.frame_block(b, k),
            (_, _, true) => self.field_block(b, k),
            (P, ..) => self.predicted(b, k),
            _ => self.bidirectional(b, k),
        }
    }
    fn independent(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        if p.interlaced {
            self.fields[k] = Self::flag(&p.kinds, b, k)?
        }
        let mask = book(b, 91)?;
        let ac = Self::flag(&p.ac, b, k)?;
        // The intra mask doubles as the choice of blocks to smooth.
        self.intra[k] = 63;
        if p.selective && !Self::flag(&p.smooth, b, k)? {
            self.intra[k] = 0
        }
        let q = self.quantizer(b, k)?;
        let mask = self.luma_mask(k, mask);
        for j in 0..6 {
            self.intra_block(b, k, j, q, mask & (32 >> j) != 0, ac)?
        }
        Some(())
    }
    fn luma_mask(&mut self, k: usize, mut mask: usize) -> usize {
        // Coded flags of luma are predicted.
        let cols = 2 * self.mw;
        for j in 0..4 {
            let (x, y) = self.cell(k, j);
            let at = y * cols + x;
            let left = x > 0 && self.coded[at - 1];
            let up = y > 2 * self.top && self.coded[at - cols];
            let above = y > 2 * self.top;
            let diagonal = x > 0 && above && self.coded[at - cols - 1];
            let guess = if diagonal == up { left } else { up };
            mask ^= usize::from(guess) << (5 - j);
            self.coded[at] = mask & (32 >> j) != 0
        }
        mask
    }
}
impl Cell {
    // Predictors from blocks with another quantizer are scaled with rounded
    // reciprocals, section 8.1.3.9.
    pub(super) fn scaled(mut self, q: usize, half: Half) -> Self {
        if self.q == q {
            return self;
        }
        let scale = |v: i32, old: i32, new: i32| {
            let recip = ((1 << 18) + new / 2) / new;
            ((v as i64 * old as i64 * recip as i64 + 0x20000) >> 18) as i32
        };
        self.dc = scale(self.dc, dc_step(self.q), dc_step(q));
        let step = |q: usize| 2 * q as i32 + half(q) - 1;
        let (old, new) = (step(self.q), step(q));
        if old != new {
            for v in self.edges.iter_mut().flatten() {
                *v = scale(*v, old, new)
            }
        }
        self
    }
}
