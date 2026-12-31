//! Inter prediction (section 7.11.3 of the specification).
use super::Frame;
use super::block::{Compound, Mi, Motion, modes};
use super::header::{Header, Sequence};
use super::intra::Place;
use super::paint::Paint;
use super::tables::*;
use super::warp;
use crate::planar::Plane;
use crate::simd::{Round, signed, signed_mut, vectorized, weigh, weigh8};
use std::sync::LazyLock;
mod motion;

/// Row length of predictions and masks.
const ROW: usize = 128;
/// Largest reference area: twice the block size and the filter length.
const EDGE: usize = 2 * ROW + 16;

/// Size of a reference relative to the current frame.
#[derive(Clone, Copy, Default)]
pub struct Scale {
    x: i64,
    y: i64,
    step: [i64; 2],
}
impl Scale {
    /// Nothing when the reference is too large or too small.
    pub fn new(h: &Header, r: &Header) -> Option<Self> {
        let valid = 2 * h.width >= r.upscaled
            && 2 * h.height >= r.height
            && h.width <= 16 * r.upscaled
            && h.height <= 16 * r.height;
        if !valid {
            return None;
        }
        let scale = |a: usize, b: usize| (((a << 14) + b / 2) / b) as i64;
        let (x, y) = (scale(r.upscaled, h.width), scale(r.height, h.height));
        Some(Self {
            x,
            y,
            step: [(x + 8) >> 4, (y + 8) >> 4],
        })
    }
    pub fn same(&self) -> bool {
        self.x == 1 << 14 && self.y == 1 << 14
    }
}
pub struct Buffers {
    pred: [[i16; ROW * ROW]; 2],
    /// A single prediction still to be blended.
    single: [u16; ROW * ROW],
    mask: [u8; ROW * ROW],
    middle: [i16; (EDGE) * ROW],
    edge: [u16; EDGE * EDGE],
}
impl Default for Buffers {
    fn default() -> Self {
        Self {
            pred: [[0; ROW * ROW]; 2],
            single: [0; ROW * ROW],
            mask: [0; ROW * ROW],
            middle: [0; EDGE * ROW],
            edge: [0; EDGE * EDGE],
        }
    }
}
/// Where a prediction goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum To {
    Picture,
    Single,
    List(usize),
}
#[derive(Clone, Copy)]
struct Area {
    plane: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

mod wedges;
use wedges::WEDGES;
#[rustfmt::skip]
const OVERLAP: [&[u8]; 5] = [
    &[45, 64],
    &[39, 50, 59, 64],
    &[36, 42, 48, 53, 57, 61, 64, 64],
    &[34, 37, 40, 43, 46, 49, 52, 54, 56, 58, 60, 61, 64, 64, 64, 64],
    &[33, 35, 36, 38, 40, 41, 43, 44, 45, 47, 48, 50, 51, 52, 53, 55,
      56, 57, 58, 59, 60, 60, 61, 62, 64, 64, 64, 64, 64, 64, 64, 64],
];

/// Weights of the two predictions by their distance from the frame.
fn distance_weights(first: i32, second: i32) -> [i32; 2] {
    let (d0, d1) = (second.abs().min(31), first.abs().min(31));
    let order = (d0 <= d1) as usize;
    let i = if d0 == 0 || d1 == 0 {
        3
    } else {
        (0..3)
            .find(|&i| {
                let w = QUANT_DIST_WEIGHT[i];
                let (a, b) = (d0 * w[order] as i32, d1 * w[1 - order] as i32);
                if order == 1 { a > b } else { a < b }
            })
            .unwrap_or(3)
    };
    let w = QUANT_DIST_LOOKUP[i];
    [w[order] as i32, w[1 - order] as i32]
}

mod masks;
impl Area {
    fn sub(self, s: &Sequence) -> (usize, usize) {
        if self.plane > 0 { (s.sx, s.sy) } else { (0, 0) }
    }
    fn overlap(self, above: bool, at: usize, step: usize, (sx, sy): (usize, usize)) -> Self {
        let a = self;
        if above {
            Area {
                x: (at * 4) >> sx,
                w: a.w.min((step * 4) >> sx),
                h: (a.h / 2).min(32 >> sy),
                ..a
            }
        } else {
            Area {
                y: (at * 4) >> sy,
                h: a.h.min((step * 4) >> sy),
                w: (a.w / 2).min(32 >> sx),
                ..a
            }
        }
    }
}
impl Paint<'_> {
    pub fn predict_inter_block(&mut self) {
        for plane in 0..1 + 2 * self.b.chroma as usize {
            let a = self.inter_area(plane);
            if let Some(mode) = self.b.interintra {
                self.mixed_intra(a, mode);
            }
            self.motion_parts(a);
            if self.b.motion == Motion::Overlapped {
                self.overlap(a);
            }
        }
    }

    fn inter_area(&self, plane: usize) -> Area {
        let b = &self.b;
        let size = b.mi.size as usize;
        let (row, col) = (b.row, b.col);
        let (sx, sy) = if plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        };
        let area = SUBSAMPLED_SIZE[size][sx][sy] as usize;
        let (w, h) = (MI_W[area] as usize * 4, MI_H[area] as usize * 4);
        Area {
            plane,
            x: (col >> sx) * 4,
            y: (row >> sy) * 4,
            w,
            h,
        }
    }
    fn mixed_intra(&mut self, a: Area, mode: u8) {
        let Area { plane, w, h, .. } = a;
        let b = &self.b;
        let place = Place {
            plane,
            x: a.x,
            y: a.y,
            w,
            h,
            left: if plane == 0 { b.left } else { b.left_uv },
            above: if plane == 0 { b.up } else { b.up_uv },
        };
        self.predict_intra(place, mode);
    }
    // Chroma of narrow blocks follows the motion of all of them.

    fn motion_parts(&mut self, a: Area) {
        let (sx, sy) = a.sub(self.s);
        let (w, h) = (a.w, a.h);
        let (row, col, mi) = (self.b.row, self.b.col, self.b.mi);
        let (nx, ny) = (
            (sx == 1 && self.b.w4 == 1) as usize,
            (sy == 1 && self.b.h4 == 1) as usize,
        );
        let split = nx + ny > 0
            && (0..=ny).all(|r| (0..=nx).all(|c| self.at(row - r, col - c).refs[0] > 0));
        if split {
            for r in 0..=ny {
                for c in 0..=nx {
                    let mi = *self.at(row - ny + r, col - nx + c);
                    let (w, h) = (w >> nx, h >> ny);
                    let part = Area {
                        x: a.x + c * w,
                        y: a.y + r * h,
                        w,
                        h,
                        ..a
                    };
                    self.predict_area(part, &mi);
                }
            }
        } else {
            self.predict_area(a, &mi);
        }
    }
    fn predict_area(&mut self, a: Area, mi: &Mi) {
        let compound = mi.refs[1] > 0;
        let interintra = self.b.interintra.is_some();
        for list in 0..1 + compound as usize {
            let to = match (compound, interintra) {
                (true, _) => To::List(list),
                (_, true) => To::Single,
                _ => To::Picture,
            };
            match self.warp_model(a, mi.refs[list]) {
                Some(model) => self.warp(a, mi.refs[list], model, to),
                None => self.motion(a, mi, list, to),
            }
        }

        if compound || interintra {
            self.blend_predictions(a, mi, interintra);
        }
    }
    fn blend_predictions(&mut self, a: Area, mi: &Mi, interintra: bool) {
        let Area { plane, x, y, w, h } = a;
        let depth = self.s.depth;
        // Fractional bits left in compound predictions.
        let post = if depth == 12 { 2 } else { 4 };
        let max = (1 << depth) - 1;

        let sub = self.build_mask(a, interintra, post);
        let t = &mut self.t.inter;
        let p = &mut self.planes[plane];
        let stride = p.stride;
        let out = p.from(x, y);
        let b = &self.b;
        if interintra {
            blend_intra(out, stride, w, h, &t.single, &t.mask, sub);
        } else {
            match b.compound {
                Compound::Average | Compound::Intra => {
                    average((out, stride), [w, h], &t.pred, [1, 1], post + 1, max)
                }
                Compound::Distance => {
                    let d = |i: usize| self.distance[mi.refs[i] as usize];
                    let weights = distance_weights(d(0), d(1));
                    average((out, stride), [w, h], &t.pred, weights, post + 4, max);
                }

                _ => blend((out, stride), [w, h], &t.pred, &t.mask, sub, post + 6, max),
            }
        }
    }
    /// Blend with the motion of the blocks above and to the left.
    fn overlap(&mut self, a: Area) {
        let b = &self.b;

        let (sx, sy) = a.sub(self.s);
        let area = SUBSAMPLED_SIZE[b.mi.size as usize][sx][sy];
        let (above, left) = (b.up && area >= 3, b.left);
        if above {
            self.overlap_pass(a, true);
        }
        if left {
            self.overlap_pass(a, false);
        }
    }
    fn overlap_pass(&mut self, a: Area, above: bool) {
        let b = &self.b;
        let (row, col, w4, h4, size) = (b.row, b.col, b.w4, b.h4, b.mi.size as usize);
        let (mut at, end, limit) = if above {
            (col, (col + w4).min(self.h.mi_cols), MI_WIDTH_LOG2[size])
        } else {
            (row, (row + h4).min(self.h.mi_rows), MI_HEIGHT_LOG2[size])
        };
        let mut left = limit.min(4);
        while left > 0 && at < end {
            let mi = if above {
                *self.at(row - 1, at | 1)
            } else {
                *self.at(at | 1, col - 1)
            };
            let step = if above { MI_W } else { MI_H }[mi.size as usize].clamp(2, 16) as usize;
            if mi.refs[0] > 0 {
                left -= 1;

                let part = a.overlap(above, at, step, a.sub(self.s));
                self.overlap_part(part, &mi, above);
            }
            at += step;
        }
    }
    fn overlap_part(&mut self, part: Area, mi: &Mi, above: bool) {
        self.motion(part, mi, 0, To::Single);
        let n = if above { part.h } else { part.w };
        let mask = OVERLAP[n.ilog2() as usize - 1];
        let p = &mut self.planes[part.plane];
        let stride = p.stride;
        let out = p.from(part.x, part.y);
        blend_overlap(
            out,
            stride,
            part.w,
            part.h,
            &self.t.inter.single,
            mask,
            above,
        );
    }
}

vectorized! {
    fn average(
        target: (&mut [u16], usize), size: [usize; 2], predictions: &[[i16; ROW * ROW]; 2],
        weights: [i32; 2], shift: u32, max: i32,
    ) {
        let (out, stride) = target;
        let [w, h] = size;
        let [a, b] = predictions;
        let half = 1 << shift >> 1;
        let lines = a.as_chunks::<ROW>().0.iter().zip(b.as_chunks::<ROW>().0.iter());
        for (o, (a, b)) in out.chunks_mut(stride).zip(lines).take(h) {
            for ((o, a), b) in o[..w].iter_mut().zip(&a[..w]).zip(&b[..w]) {
                let v = *a as i32 * weights[0] + *b as i32 * weights[1];
                *o = ((v + half) >> shift).clamp(0, max) as u16;
            }
        }
    }
    fn difference(
        mask: &mut [u8; ROW * ROW], w: usize, h: usize,
        a: &[i16; ROW * ROW], b: &[i16; ROW * ROW], shift: u32, inverse: bool,
    ) {
        let half = 1 << shift >> 1;
        let lines = a.as_chunks::<ROW>().0.iter().zip(b.as_chunks::<ROW>().0.iter());
        for (m, (a, b)) in mask.as_chunks_mut::<ROW>().0.iter_mut().zip(lines).take(h) {
            for ((m, a), b) in m[..w].iter_mut().zip(&a[..w]).zip(&b[..w]) {
                let d = ((*a as i32 - *b as i32).abs() + half) >> shift;
                let v = (38 + (d >> 4)).min(64) as u8;
                *m = if inverse { 64 - v } else { v };
            }
        }
    }
    fn blend(
        target: (&mut [u16], usize), size: [usize; 2], predictions: &[[i16; ROW * ROW]; 2],
        mask: &[u8; ROW * ROW], sub: [usize; 2], shift: u32, max: i32,
    ) {
        let (out, stride) = target;
        let [w, h] = size;
        let [a, b] = predictions;
        let half = 1 << shift >> 1;
        let lines = a.as_chunks::<ROW>().0.iter().zip(b.as_chunks::<ROW>().0.iter());
        let mut m = [0u8; ROW];
        for (y, (o, (a, b))) in out.chunks_mut(stride).zip(lines).take(h).enumerate() {
            mask_line(mask, y, sub, &mut m[..w]);
            for (((o, a), b), m) in o[..w].iter_mut().zip(&a[..w]).zip(&b[..w]).zip(&m[..w]) {
                let m = *m as i32;
                let v = m * *a as i32 + (64 - m) * *b as i32;
                *o = ((v + half) >> shift).clamp(0, max) as u16;
            }
        }
    }
    /// Blend a prediction with the intra prediction already in place.
    fn blend_intra(
        out: &mut [u16], stride: usize, w: usize, h: usize,
        inter: &[u16; ROW * ROW], mask: &[u8; ROW * ROW], sub: [usize; 2],
    ) {
        let mut m = [0u8; ROW];
        let rows = out.chunks_mut(stride).zip(inter.as_chunks::<ROW>().0);
        for (y, (o, p)) in rows.take(h).enumerate() {
            mask_line(mask, y, sub, &mut m[..w]);
            for ((o, p), m) in o[..w].iter_mut().zip(&p[..w]).zip(&m[..w]) {
                let m = *m as u32;
                *o = ((m * *o as u32 + (64 - m) * *p as u32 + 32) >> 6) as u16;
            }
        }
    }
    fn blend_overlap(
        out: &mut [u16], stride: usize, w: usize, h: usize,
        other: &[u16; ROW * ROW], mask: &[u8], above: bool,
    ) {
        let rows = out.chunks_mut(stride).zip(other.as_chunks::<ROW>().0);
        for (y, (o, p)) in rows.take(h).enumerate() {
            let mix = |o: u16, p: u16, m: u8| {
                ((m as u32 * o as u32 + (64 - m as u32) * p as u32 + 32) >> 6) as u16
            };
            if above {
                let m = mask[y];
                for (o, p) in o[..w].iter_mut().zip(&p[..w]) {
                    *o = mix(*o, *p, m);
                }
            } else {
                for ((o, p), m) in o[..w].iter_mut().zip(&p[..w]).zip(mask) {
                    *o = mix(*o, *p, *m);
                }
            }
        }
    }
}
/// One line of a luma mask at the resolution of the plane.
#[inline(always)]
fn mask_line(mask: &[u8; ROW * ROW], y: usize, sub: [usize; 2], out: &mut [u8]) {
    let w = out.len();
    match sub {
        [0, _] => out.copy_from_slice(&mask[y * ROW..][..w]),
        [_, 0] => {
            let m = &mask[y * ROW..][..2 * w];
            for (o, m) in out.iter_mut().zip(m.as_chunks::<2>().0.iter()) {
                *o = (m[0] + m[1]).div_ceil(2);
            }
        }
        _ => {
            let a = &mask[2 * y * ROW..][..2 * w];
            let b = &mask[(2 * y + 1) * ROW..][..2 * w];
            for ((o, a), b) in out
                .iter_mut()
                .zip(a.as_chunks::<2>().0.iter())
                .zip(b.as_chunks::<2>().0.iter())
            {
                *o = ((a[0] as u16 + a[1] as u16 + b[0] as u16 + b[1] as u16 + 2) >> 2) as u8;
            }
        }
    }
}
/// Whether all references of an inter frame can be used.
pub fn usable(s: &Sequence, h: &Header, r: &Frame) -> Option<Scale> {
    if !s.same_format(&r.sequence) {
        return None;
    }
    Scale::new(h, &r.header)
}

#[cfg(test)]
mod tests;
