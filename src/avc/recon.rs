// Reconstruction of macroblocks from predictions and coefficients.
use super::{
    frame::*,
    intra,
    sample::Sample,
    slice::{Slice, cell},
    tables::*,
    transform::*,
};
type Fault = Option<()>;

fn predict<P: Sample>(
    out: &mut [P],
    (from, step): (usize, usize),
    (mode, near, max): (u8, intra::Near, i32),
    (large, plain): (bool, bool),
) -> Fault {
    if large && plain && mode < 2 {
        // Old x264 versions left the edge unfiltered here.
        if mode == 0 && !near.top || mode == 1 && !near.left {
            return None;
        }
        intra::straight(out, (from, step), (8, 8), mode == 0)
    } else if large {
        intra::eight(out, (from, step), (mode, max), near)?
    } else {
        intra::four(out, (from, step), (mode, max), near)?
    }
    Some(())
}

fn accumulate(all: &mut [i32; 256], (w, h): (usize, usize), down: bool) {
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if down && y > 0 {
                all[i] = all[i].wrapping_add(all[i - w])
            } else if !down && x > 0 {
                all[i] = all[i].wrapping_add(all[i - 1])
            }
        }
    }
}
impl<P: Sample> Slice<'_, '_, P> {
    /// Planes coded like luma.
    fn full_planes(&self) -> usize {
        if self.format == 3 { 3 } else { 1 }
    }
    fn coeff_cell(&self, p: usize, k: usize) -> usize {
        let (x, y) = if p > 0 && self.format < 3 {
            (k % 2, k / 2)
        } else {
            BLOCK[k]
        };
        cell(x, y)
    }
    #[inline(always)]
    fn add_large(&mut self, p: usize, k: usize, (at, step): (usize, usize), way: Option<bool>) {
        let plane = self.luma_plane() + p;
        let i = self.coeff_cell(p, k);
        let n = self.counts[p][i];
        let max = self.max[(p > 0) as usize];
        let out = &mut self.planes[plane][at..];
        let start = p * 256 + k * 16;
        let c: &mut [i32; 64] = (&mut self.coeffs[start..start + 64]).try_into().unwrap();
        if self.i.sps.lossless && self.qp == 0 {
            bypass((out, step), (c, 8), way, max)
        } else {
            // Variable length codes spread the count over four blocks.
            let n = if self.i.pps.cabac {
                n
            } else {
                let counts = &self.counts[p];
                counts[i] + counts[i + 1] + counts[i + 8] + counts[i + 9]
            };
            if n > 0 {
                add8((out, step), c, n == 1 && c[0] != 0, max)
            }
        }
    }
    /// Add the residual of one 4x4 or 8x8 block with index `k` in 4x4 units.
    #[inline(always)]
    fn add(
        &mut self,
        p: usize,
        k: usize,
        place: (usize, usize),
        (large, way): (bool, Option<bool>),
    ) {
        if large {
            return self.add_large(p, k, place, way);
        }
        let (at, step) = place;
        let plane = self.luma_plane() + p;
        let n = self.counts[p][self.coeff_cell(p, k)];
        let max = self.max[(p > 0) as usize];
        let out = &mut self.planes[plane][at..];
        let start = p * 256 + k * 16;
        let c: &mut [i32; 16] = (&mut self.coeffs[start..start + 16]).try_into().unwrap();
        if n == 0 && c[0] == 0 {
            return;
        }
        if self.i.sps.lossless && self.qp == 0 {
            bypass((out, step), (c, 4), way, max)
        } else {
            // One coefficient at position zero, or a separately coded DC.
            let single = n == 0 || n == 1 && c[0] != 0 && c[1..].iter().all(|&v| v == 0);
            add4((out, step), c, single, max)
        }
    }
    pub fn intra_blocks(&mut self, modes: &[i8; 16], large: bool) -> Fault {
        let (left, near) = self.usable();
        let plain = self.i.legacy && self.lossless();
        for p in 0..self.full_planes() {
            let plane = self.luma_plane() + p;
            let max = self.max[(p > 0) as usize];
            let (base, step) = self.place(plane, 16, 16);
            for k in (0..16).step_by(if large { 4 } else { 1 }) {
                let (x, y) = BLOCK[k];
                let near = near.inner(left, (x, y), if large { 2 } else { 1 });
                let at = base + y * 4 * step + x * 4;
                let mode = modes[y * 4 + x] as u8;
                let (out, start) = self.planes[plane].tail();
                let from = at - start;
                predict(out, (from, step), (mode, near, max), (large, plain))?;
                let way = (mode < 2).then_some(mode == 0);
                self.add(p, k, (at, step), (large, way))
            }
        }
        Some(())
    }
    pub fn intra_whole(&mut self, mode: u8) -> Fault {
        let near = self.usable().1;
        for p in 0..self.full_planes() {
            let plane = self.luma_plane() + p;
            let max = self.max[(p > 0) as usize];
            let (base, step) = self.place(plane, 16, 16);
            let (out, start) = self.planes[plane].tail();
            intra::sixteen(out, (base - start, step), (mode, max), near)?;
            if self.lossless() && mode < 2 {
                self.long_bypass((p, plane), (base, step), (16, 16), mode == 0);
                continue;
            }
            for (k, (x, y)) in BLOCK.into_iter().enumerate() {
                self.add(p, k, (base + y * 4 * step + x * 4, step), (false, None))
            }
        }
        Some(())
    }

    fn bypass_coeffs(&mut self, p: usize, (w, h): (usize, usize)) -> [i32; 256] {
        let mut all = [0i32; 256];
        let blocks = w * h / 16;
        for (k, &block) in BLOCK.iter().take(blocks).enumerate() {
            let (x, y) = if w == 8 { (k % 2, k / 2) } else { block };
            let c = &mut self.coeffs[p * 256 + k * 16..][..16];
            for i in 0..16 {
                all[(y * 4 + i / 4) * w + x * 4 + i % 4] = c[i]
            }
            c.fill(0)
        }
        all
    }
    /// Residual accumulated over a whole lossless macroblock.
    fn long_bypass(
        &mut self,
        (p, plane): (usize, usize),
        (base, step): (usize, usize),
        (w, h): (usize, usize),
        down: bool,
    ) {
        let mut all = self.bypass_coeffs(p, (w, h));
        accumulate(&mut all, (w, h), down);
        let max = self.max[(p > 0) as usize];
        let out = &mut self.planes[plane][base..];
        for (line, row) in out.chunks_mut(step).zip(all.chunks_exact(w)).take(h) {
            for (p, &v) in line.iter_mut().zip(row) {
                *p = P::clip(p.int().wrapping_add(v), max)
            }
        }
    }
    pub fn intra_chroma(&mut self, mode: u8) -> Fault {
        if !matches!(self.format, 1 | 2) {
            return Some(());
        }
        let (left, near) = self.usable();
        let (w, h) = self.chroma_size();
        for p in 1..3 {
            let (base, step) = self.place(p, w, h);
            let (out, start) = self.planes[p].tail();
            let at = base - start;
            intra::chroma(out, (at, step, h), (mode, self.max[1]), (near, left))?;
            if self.lossless() && matches!(mode, 1 | 2) {
                self.long_bypass((p, p), (base, step), (w, h), mode == 2)
            }
        }
        if self.grid.cbp[self.s.at] & 0x30 != 0 {
            self.chroma_blocks()
        }
        Some(())
    }
    fn chroma_blocks(&mut self) {
        let (w, h) = self.chroma_size();
        for p in 1..3 {
            let (base, step) = self.place(p, w, h);
            for k in 0..h / 2 {
                let at = base + k / 2 * 4 * step + k % 2 * 4;
                self.add(p, k, (at, step), (false, None))
            }
        }
    }
    pub fn inter_residual(&mut self, cbp: usize) {
        let large = self.kind & LARGE != 0;
        for p in 0..self.full_planes() {
            let plane = self.luma_plane() + p;
            let (base, step) = self.place(plane, 16, 16);
            for k in (0..16).step_by(if large { 4 } else { 1 }) {
                if cbp >> (k / 4) & 1 != 0 {
                    let (x, y) = BLOCK[k];
                    self.add(p, k, (base + y * 4 * step + x * 4, step), (large, None))
                }
            }
        }
        if cbp > 15 && self.format < 3 {
            self.chroma_blocks()
        }
    }
}

#[test]
fn lossless_accumulation_stops_at_the_chroma_boundary() {
    let mut horizontal = [1; 256];
    let mut vertical = horizontal;
    accumulate(&mut horizontal, (8, 16), false);
    accumulate(&mut vertical, (8, 16), true);
    assert_eq!(&horizontal[120..128], &[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(&vertical[120..128], &[16; 8]);
    assert_eq!(horizontal[128], 1);
    assert_eq!(vertical[128], 1);
}
