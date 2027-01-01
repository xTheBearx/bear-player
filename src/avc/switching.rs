// Switching pictures of the extended profile, sections 8.6.1 and 8.6.2. The
// prediction is transformed and quantized together with the coded levels, so
// different streams can reconstruct the same picture.
use super::{
    intra::{self, Near},
    sample::Sample,
    slice::Slice,
    tables::{BLOCK, chroma_qp},
    transform::{forward4, inverse4},
};

const SCALE: [[i32; 3]; 6] = [
    [10, 16, 13],
    [11, 18, 14],
    [13, 20, 16],
    [14, 23, 18],
    [16, 25, 20],
    [18, 29, 23],
];
const LEVEL: [[i32; 3]; 6] = [
    [13107, 5243, 8066],
    [11916, 4660, 7490],
    [10082, 4194, 6554],
    [9362, 3647, 5825],
    [8192, 3355, 5243],
    [7282, 2893, 4559],
];
/// Class of a coefficient: both positions even, both odd, or mixed.
fn class(i: usize) -> usize {
    match (i % 2, i / 4 % 2) {
        (0, 0) => 0,
        (1, 1) => 1,
        _ => 2,
    }
}
/// Quantizers for the coded levels and for the switched picture.
#[derive(Clone, Copy)]
struct Steps {
    qp: usize,
    qs: usize,
    /// Levels were coded relative to the quantized prediction.
    switched: bool,
}
impl Steps {
    fn quantize(&self, v: i32, class: usize, extra: usize) -> i32 {
        let bits = 15 + self.qs / 6 + extra;
        let level = (v.unsigned_abs() as i64 * LEVEL[self.qs % 6][class] as i64
            + (1 << (bits - 1)))
            >> bits;
        level as i32 * v.signum()
    }
    /// Combine a transformed prediction with a level. `extra` is one for the
    /// second transform of chroma.
    fn merge(&self, prediction: i32, level: i32, class: usize, extra: usize) -> i32 {
        let level = level.clamp(-(1 << 17), 1 << 17);
        let level = if self.switched {
            level + self.quantize(prediction, class, extra)
        } else {
            let gain = SCALE[self.qp % 6][class] as i64 * [16, 25, 20][class];
            let v = ((level as i64 * gain) << (self.qp / 6)) >> (6 - extra);
            self.quantize(prediction.wrapping_add(v as i32), class, extra)
        };
        level.wrapping_mul(SCALE[self.qs % 6][class]) << (self.qs / 6)
    }
}
impl<P: Sample> Slice<'_, '_, P> {
    fn steps(&self, p: usize) -> Steps {
        let h = self.i.header;
        let map = |q: i32| {
            if p == 0 {
                q
            } else {
                chroma_qp(q, self.i.pps.chroma[p - 1], 0, 0)
            }
        };
        Steps {
            qp: map(self.qp).clamp(0, 51) as usize,
            qs: map(h.qs).clamp(0, 51) as usize,
            switched: h.switching || h.kind.intra(),
        }
    }
    fn load(&self, p: usize, at: usize, step: usize) -> [i32; 16] {
        std::array::from_fn(|i| self.planes[p][at + i / 4 * step + i % 4].int())
    }
    fn switch_luma(&mut self, k: usize, at: usize, step: usize) {
        let steps = self.steps(0);
        let mut c = forward4(&self.load(0, at, step));
        let levels = &mut self.coeffs[k * 16..][..16];
        for (i, c) in c.iter_mut().enumerate() {
            *c = steps.merge(*c, levels[i], class(i), 0)
        }
        levels.fill(0);
        inverse4(&mut self.planes[0][at..], step, &c, self.max[0])
    }
    fn switch_chroma(&mut self) {
        for p in 1..3 {
            let steps = self.steps(p);
            let (base, step) = self.place(p, 8, 8);
            let at = |k: usize| base + k / 2 * 4 * step + k % 2 * 4;
            let mut blocks: [[i32; 16]; 4] =
                std::array::from_fn(|k| forward4(&self.load(p, at(k), step)));
            let levels = &mut self.coeffs[p * 256..][..64];
            let turn = |v: [i32; 4]| {
                let (a, b) = (v[0] + v[1], v[0] - v[1]);
                let (c, d) = (v[2] + v[3], v[2] - v[3]);
                [a + c, b + d, a - c, b - d]
            };
            let dc = turn(std::array::from_fn(|k| blocks[k][0]));
            let dc = turn(std::array::from_fn(|k| {
                steps.merge(dc[k], levels[k * 16], 0, 1)
            }));
            for (k, block) in blocks.iter_mut().enumerate() {
                for i in 1..16 {
                    block[i] = steps.merge(block[i], levels[k * 16 + i], class(i), 0)
                }
                block[0] = dc[k] >> 1
            }
            levels.fill(0);
            for (k, block) in blocks.iter().enumerate() {
                inverse4(&mut self.planes[p][at(k)..], step, block, self.max[1])
            }
        }
    }
    /// Finish an inter macroblock of a switching slice.
    pub fn switch_inter(&mut self) {
        let (base, step) = self.place(0, 16, 16);
        for (k, (x, y)) in BLOCK.into_iter().enumerate() {
            self.switch_luma(k, base + y * 4 * step + x * 4, step)
        }
        if self.format == 1 {
            self.switch_chroma()
        }
    }
    /// Decode an intra macroblock of type SI.
    pub fn switch_intra(&mut self) -> Option<()> {
        let modes = self.intra_modes(false);
        self.grid.modes[self.s.at] = modes;
        let chroma = self.chroma_mode()?;
        let cbp = self.pattern(true)?;
        self.update_quantizer(cbp)?;
        self.residual(cbp, false)?;
        let (left, near) = self.usable();
        let (base, step) = self.place(0, 16, 16);
        for (k, (x, y)) in BLOCK.into_iter().enumerate() {
            let near = near.inner(left, (x, y), 1);
            let at = base + y * 4 * step + x * 4;
            let mode = modes[y * 4 + x] as u8;
            let (out, start) = self.planes[0].tail();
            intra::four(out, (at - start, step), (mode, self.max[0]), near)?;
            self.switch_luma(k, at, step)
        }
        if self.format == 1 {
            self.switch_chroma_intra(chroma, near, left)?;
        }
        Some(())
    }
    fn switch_chroma_intra(&mut self, chroma: u8, near: Near, left: [bool; 2]) -> Option<()> {
        let (base, step) = self.place(1, 8, 8);
        for p in 1..3 {
            let (plane, start) = self.planes[p].tail();
            intra::chroma(
                plane,
                (base - start, step, 8),
                (chroma, self.max[1]),
                (near, left),
            )?
        }
        self.switch_chroma();
        Some(())
    }
}
impl Near {
    fn inner_right(self, x: usize, y: usize, w: usize) -> bool {
        if y > 0 {
            x + w < 4 && (w == 2 || y % 2 == 0 || x % 2 == 0)
        } else if x + w < 4 {
            self.top
        } else {
            self.right
        }
    }
    /// Availability around block (`x`, `y`) of a macroblock, in 4x4 units.
    /// `w` is the block width.
    pub fn inner(self, left: [bool; 2], (x, y): (usize, usize), w: usize) -> Self {
        Self {
            left: x > 0 || left[y / 2],
            top: y > 0 || self.top,
            right: self.inner_right(x, y, w),
            corner: match (x, y) {
                (0, 0) => self.corner,
                (0, _) => left[(y - 1) / 2],
                (_, 0) => self.top,
                _ => true,
            },
        }
    }
}
