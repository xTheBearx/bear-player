//! Reconstruction of parsed blocks: prediction and residual.
use super::Frame;
use super::block::{Area, Block, ColorMap, Decoded, Log, Maps, Mark, Mi, distances, modes};
use super::header::{Header, Sequence};
use super::inter::{Buffers, Scale};
use super::intra::Place;
use super::residual::{Spot, Walk};
use super::tables::*;
use super::transform;
use crate::planar::Plane;
use crate::pool::Writer;
use std::sync::Arc;

/// Buffers reused from block to block.
pub struct Easel {
    /// Coefficients of a transform block, all zero in between.
    values: [i32; 32 * 32],
    /// Palette indices of luma and chroma, 64 to a row.
    pub color_map: [ColorMap; 2],
    pub colors: [[u16; 8]; 3],
    /// Decoded 4x4 blocks around and in the superblock, a bit per column.
    pub decoded: Decoded,
    pub inter: Buffers,
    /// Transform sizes of luma and chroma for each 4x4 block.
    pub lf_tx: [Vec<u8>; 2],
}
impl Default for Easel {
    fn default() -> Self {
        Self {
            values: [0; 32 * 32],
            color_map: Default::default(),
            colors: Default::default(),
            decoded: Default::default(),
            inter: Default::default(),
            lf_tx: Default::default(),
        }
    }
}
/// A tile whose blocks are being reconstructed.
pub struct Paint<'a> {
    pub s: &'a Sequence,
    pub h: &'a Header,
    pub area: Area,
    pub planes: &'a mut [Plane<Writer<u16>>; 3],
    pub mi: &'a [Mi],
    pub stride: usize,
    pub inter_tx: &'a [u8],
    pub refs: &'a [Option<Arc<Frame>>; 7],
    pub scales: &'a [Scale; 7],
    /// Frames from each reference to this one.
    pub distance: [i32; 8],
    pub b: Block,
    pub t: &'a mut Easel,
}
impl<'a> Paint<'a> {
    pub fn new(
        picture: super::Picture<'a>,
        area: Area,
        planes: &'a mut [Plane<Writer<u16>>; 3],
        (maps, t): (&'a Maps, &'a mut Easel),
    ) -> Self {
        let super::Picture { s, h, refs, scales } = picture;
        Self {
            s,
            h,
            area,
            planes,
            mi: &maps.mi,
            stride: h.mi_cols.next_multiple_of(32),
            inter_tx: &maps.inter_tx,
            refs,
            scales,
            distance: distances(s, h),
            b: Block::new(),
            t,
        }
    }
    /// Reconstruct blocks up to a number of them, starting with a superblock.
    pub fn blocks(&mut self, log: &Log, at: &mut Mark, end: usize) {
        let n = if self.s.sb128 { 32 } else { 16 };
        let mut current = None;
        while at.blocks < end {
            self.b = log.next(at, self.h, self.mi, self.stride);
            let corner = (self.b.row & !(n - 1), self.b.col & !(n - 1));
            if current != Some(corner) {
                current = Some(corner);
                self.clear_decoded(corner.0, corner.1, n)
            }
            self.block(log, at)
        }
    }
    pub fn at(&self, row: usize, col: usize) -> &Mi {
        &self.mi[row * self.stride + col]
    }
    fn clear_decoded(&mut self, row: usize, col: usize, n: usize) {
        for (plane, rows) in self.t.decoded.0.iter_mut().enumerate() {
            let (sx, sy) = if plane > 0 {
                (self.s.sx, self.s.sy)
            } else {
                (0, 0)
            };
            let w = ((self.area.right - col) >> sx).min((n >> sx) + 1);
            let h = ((self.area.bottom - row) >> sy).min(n >> sy);
            // Bit 0 is the column to the left.
            rows[0] = (1 << (w + 1)) - 1;
            for (y, v) in rows[1..].iter_mut().enumerate() {
                *v = (y < h) as u64;
            }
        }
    }
    fn block(&mut self, log: &Log, at: &mut Mark) {
        let b = self.b;
        for (p, colors) in [0..1, 1..3].into_iter().enumerate() {
            if b.palette(p) {
                let size = b.palette_area(self.s, p);
                let t = &mut *self.t;
                log.next_palette(at, &mut t.colors[colors], &mut t.color_map[p], size)
            }
        }
        if b.mi.inter {
            self.predict_inter_block();
        }
        let walk = Walk {
            s: self.s,
            h: self.h,
            inter_tx: self.inter_tx,
            stride: self.stride,
        };
        // The extent of reconstructed luma samples.
        let mut luma = [0; 2];
        walk.each(&b, |spot| self.transform_block(spot, &mut luma, log, at))
    }
    fn transform_block(&mut self, at: Spot, luma: &mut [usize; 2], log: &Log, mark: &mut Mark) {
        let tx = at.tx;
        let (w, h) = (1 << TX_WIDTH_LOG2[tx], 1 << TX_HEIGHT_LOG2[tx]);
        if !self.b.mi.inter {
            self.intra_transform(at, luma, (w, h));
        }
        if !self.b.mi.skip {
            self.add_residual(at, log, mark);
        }
        self.record_transform(at, (w, h));
    }
    fn transform_place(&self, at: Spot, (w, h): (usize, usize)) -> Place {
        let Spot {
            plane, x, y, first, ..
        } = at;
        let b = &self.b;
        let (left, above) = if plane == 0 {
            (b.left, b.up)
        } else {
            (b.left_uv, b.up_uv)
        };
        Place {
            plane,
            x,
            y,
            w,
            h,
            left: !first[0] || left,
            above: !first[1] || above,
        }
    }
    fn intra_transform(&mut self, at: Spot, luma: &mut [usize; 2], (w, h): (usize, usize)) {
        let place = self.transform_place(at, (w, h));
        let plane = at.plane;
        let b = &self.b;
        if b.palette(plane) {
            self.predict_palette(place);
        } else {
            let mode = if plane == 0 { b.mi.mode } else { b.mi.uv_mode };
            let from_luma = plane > 0 && mode == modes::CFL;
            self.predict_intra(place, if from_luma { modes::DC } else { mode });
            if from_luma {
                self.predict_from_luma(place, *luma);
            }
        }
        if plane == 0 {
            *luma = [at.x + w, at.y + h];
        }
    }

    fn record_transform(&mut self, at: Spot, (w, h): (usize, usize)) {
        let Spot {
            plane, x, y, tx, ..
        } = at;
        let (sx, sy) = if plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        };
        let (x4, y4, w4, h4) = (x / 4, y / 4, w / 4, h / 4);
        if plane < 2 {
            let map = &mut self.t.lf_tx[plane];
            for line in map[y4 * self.stride..].chunks_mut(self.stride).take(h4) {
                line[x4..(x4 + w4).min(self.stride)].fill(tx as u8);
            }
        }
        let mask = if self.s.sb128 { 31 } else { 15 };
        let (row, col) = (y4 & (mask >> sy), x4 & (mask >> sx));
        let bits = ((1u64 << w4) - 1) << (col + 1);
        for v in &mut self.t.decoded.0[plane][row + 1..][..h4] {
            *v |= bits;
        }
    }
    /// Add the next transform block of the log to the prediction.
    fn add_residual(&mut self, at: Spot, log: &Log, mark: &mut Mark) {
        let unit = log.units[mark.units];
        mark.units += 1;
        if unit.count == 0 {
            return;
        }
        let t = &mut *self.t;
        for v in &log.values[mark.values..][..unit.count as usize] {
            t.values[(v & 1023) as usize] = v >> 10
        }
        mark.values += unit.count as usize;
        let p = &mut self.planes[at.plane];
        let stride = p.stride;
        let out = p.from(at.x, at.y);
        if self.b.lossless {
            transform::walsh(&mut t.values, out, stride, self.s.depth);
        } else {
            transform::inverse(&mut t.values, (at.tx, unit), (out, stride), self.s.depth);
        }
    }
}
