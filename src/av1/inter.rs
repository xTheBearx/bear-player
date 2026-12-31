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

type Wedges = Vec<[[Vec<u8>; 16]; 2]>;
/// Wedge masks by block size, sign and index.
static WEDGES: LazyLock<Wedges> = LazyLock::new(|| {
    const N: usize = 64;
    let mut master = vec![[[0u8; N]; N]; 6];
    for i in 0..N {
        for j in 0..N {
            let shift = 16 - (i / 2) as i32 - (i & 1) as i32;
            let at = (j as i32 - shift).clamp(0, 63) as usize;
            let v = if i & 1 == 0 {
                WEDGE_EVEN[at]
            } else {
                WEDGE_ODD[at]
            };
            master[3][i][j] = v;
            master[2][j][i] = v;
            master[4][i][N - 1 - j] = 64 - v;
            master[5][N - 1 - j][i] = 64 - v;
            master[1][i][j] = WEDGE_VERTICAL[j];
            master[0][j][i] = WEDGE_VERTICAL[j];
        }
    }
    (0..22)
        .map(|size| {
            let mut out: [[Vec<u8>; 16]; 2] = Default::default();
            if WEDGE_BITS[size] == 0 {
                return out;
            }
            let (w, h) = (MI_W[size] as usize * 4, MI_H[size] as usize * 4);
            let shape = match h.cmp(&w) {
                std::cmp::Ordering::Greater => 0,
                std::cmp::Ordering::Less => 1,
                _ => 2,
            };
            for (i, code) in WEDGE_CODEBOOK[shape].iter().enumerate() {
                let m = &master[code[0] as usize];
                let x = 32 - ((code[1] as usize * w) >> 3);
                let y = 32 - ((code[2] as usize * h) >> 3);
                let sum: usize = m[y][x..x + w].iter().map(|&v| v as usize).sum::<usize>()
                    + (1..h).map(|r| m[y + r][x] as usize).sum::<usize>();
                let average = (sum + (w + h - 1) / 2) / (w + h - 1);
                let flip = (average < 32) as usize;
                let mask: Vec<u8> = (y..y + h).flat_map(|r| m[r][x..x + w].to_vec()).collect();
                out[1 - flip][i] = mask.iter().map(|v| 64 - v).collect();
                out[flip][i] = mask;
            }
            out
        })
        .collect()
});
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

impl Paint<'_> {
    pub fn predict_inter_block(&mut self) {
        let b = &self.b;
        let size = b.mi.size as usize;
        let (row, col, mi, interintra) = (b.row, b.col, b.mi, b.interintra);
        for plane in 0..1 + 2 * b.chroma as usize {
            let (sx, sy) = if plane > 0 {
                (self.s.sx, self.s.sy)
            } else {
                (0, 0)
            };
            let area = SUBSAMPLED_SIZE[size][sx][sy] as usize;
            let (w, h) = (MI_W[area] as usize * 4, MI_H[area] as usize * 4);
            let a = Area {
                plane,
                x: (col >> sx) * 4,
                y: (row >> sy) * 4,
                w,
                h,
            };
            if let Some(mode) = interintra {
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
            if self.b.motion == Motion::Overlapped {
                self.overlap(a);
            }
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
                Some((model, shear)) => self.warp(a, mi.refs[list], &model, shear, to),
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
        let (sx, sy) = if plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        };
        // Fractional bits left in compound predictions.
        let post = if depth == 12 { 2 } else { 4 };
        let max = (1 << depth) - 1;
        let t = &mut self.t.inter;
        let p = &mut self.planes[plane];
        let stride = p.stride;
        let out = p.from(x, y);
        let [p0, p1] = &t.pred;
        let b = &self.b;
        let size = b.mi.size as usize;
        let wedge = |mask: &mut [u8]| {
            let m = &WEDGES[size][b.wedge_sign][b.wedge];
            for (o, m) in mask.chunks_mut(ROW).zip(m.chunks_exact(w)) {
                o[..w].copy_from_slice(m);
            }
        };
        if interintra {
            let whole = b.compound == Compound::Wedge;
            if whole && plane == 0 {
                wedge(&mut t.mask);
            } else if !whole {
                let scale = ROW / w.max(h);
                for (i, m) in t.mask.chunks_mut(ROW).take(h).enumerate() {
                    for (j, m) in m[..w].iter_mut().enumerate() {
                        *m = match b.interintra {
                            Some(modes::V) => II_WEIGHTS[i * scale],
                            Some(modes::H) => II_WEIGHTS[j * scale],
                            Some(modes::SMOOTH) => II_WEIGHTS[i.min(j) * scale],
                            _ => 32,
                        };
                    }
                }
            }
            let sub = if whole { [sx, sy] } else { [0; 2] };
            blend_intra(out, stride, w, h, &t.single, &t.mask, sub);
        } else {
            match b.compound {
                Compound::Average | Compound::Intra => {
                    average(out, stride, w, h, p0, p1, [1, 1], post + 1, max)
                }
                Compound::Distance => {
                    let d = |i: usize| self.distance[mi.refs[i] as usize];
                    let weights = distance_weights(d(0), d(1));
                    average(out, stride, w, h, p0, p1, weights, post + 4, max);
                }
                kind => {
                    if plane == 0 && kind == Compound::Wedge {
                        wedge(&mut t.mask);
                    } else if plane == 0 {
                        let shift = depth as u32 - 8 + post;
                        difference(&mut t.mask, w, h, p0, p1, shift, b.mask_inverse);
                    }
                    blend(out, stride, w, h, p0, p1, &t.mask, [sx, sy], post + 6, max);
                }
            }
        }
    }
    /// Blend with the motion of the blocks above and to the left.
    fn overlap(&mut self, a: Area) {
        let b = &self.b;
        let (row, col, w4, h4, size) = (b.row, b.col, b.w4, b.h4, b.mi.size as usize);
        let (sx, sy) = if a.plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        };
        let (up, left) = (b.up, b.left);
        for pass in 0..2 {
            let above = pass == 0;
            let area = SUBSAMPLED_SIZE[size][sx][sy];
            if above && (!up || area < 3) || !above && !left {
                continue;
            }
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
                    let part = if above {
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
                    };
                    self.motion(part, &mi, 0, To::Single);
                    let n = if above { part.h } else { part.w };
                    let mask = OVERLAP[n.ilog2() as usize - 1];
                    let p = &mut self.planes[a.plane];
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
                at += step;
            }
        }
    }
}

vectorized! {
    fn average(
        out: &mut [u16], stride: usize, w: usize, h: usize,
        a: &[i16; ROW * ROW], b: &[i16; ROW * ROW], weights: [i32; 2], shift: u32, max: i32,
    ) {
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
        out: &mut [u16], stride: usize, w: usize, h: usize,
        a: &[i16; ROW * ROW], b: &[i16; ROW * ROW], mask: &[u8; ROW * ROW],
        sub: [usize; 2], shift: u32, max: i32,
    ) {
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
