//! Inter prediction (section 7.11.3 of the specification).
use super::Frame;
use super::block::{Compound, Mi, Motion, modes};
use super::header::{Header, Sequence};
use super::intra::Place;
use super::paint::Paint;
use super::tables::*;
use super::warp;
use crate::mc::term8;
use crate::planar::Plane;
use crate::simd::vectorized;
use std::sync::LazyLock;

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
        let Area { plane, x, y, w, h } = a;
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
        } else if compound {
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
    /// The affine transformation that replaces plain motion, if any.
    fn warp_model(&self, a: Area, r: i8) -> Option<([i32; 6], warp::Shear)> {
        let b = &self.b;
        if a.w < 8 || a.h < 8 || self.h.integer_mv || r <= 0 {
            return None;
        }
        if b.motion == Motion::Warped
            && let Some(model) = b.warp
        {
            return warp::shear(&model).map(|s| (model, s));
        }
        let (kind, model) = self.h.gm[r as usize];
        let global = matches!(b.mi.mode, modes::GLOBAL | modes::GLOBAL_GLOBAL);
        if !global || kind <= 1 || !self.scales[r as usize - 1].same() {
            return None;
        }
        warp::shear(&model).map(|s| (model, s))
    }
    fn warp(&mut self, a: Area, r: i8, model: &[i32; 6], shear: warp::Shear, to: To) {
        let Some(frame) = self.refs[r as usize - 1].as_deref() else {
            return;
        };
        let depth = self.s.depth;
        let (sx, sy) = if a.plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        };
        let compound = matches!(to, To::List(_));
        let first = if depth == 12 { 5 } else { 3 };
        let round = [first, if compound { 7 } else { 14 - first }];
        let max = (1 << depth) - 1;
        let t = &mut self.t.inter;
        for y in (0..a.h).step_by(8) {
            for x in (0..a.w).step_by(8) {
                let px = ((a.x + x + 4) << sx) as i64;
                let py = ((a.y + y + 4) << sy) as i64;
                let m = model.map(|v| v as i64);
                let dx = (m[2] * px + m[3] * py + m[0]) >> sx;
                let dy = (m[4] * px + m[5] * py + m[1]) >> sy;
                let at = [(dx >> 16) - 7, (dy >> 16) - 7];
                frame.wait(at[1] + 15, a.plane);
                let src = frame.planes[a.plane].view();
                let (view, stride) = window(src, at, [15, 15], &mut t.edge);
                let mut out = [[0; 8]; 8];
                let frac = [(dx & 0xffff) as i32, (dy & 0xffff) as i32];
                warp::block(view, stride, frac, shear, round, &mut out);
                match to {
                    To::List(i) => {
                        for (o, v) in t.pred[i][y * ROW + x..].chunks_mut(ROW).zip(&out) {
                            for (o, v) in o.iter_mut().zip(v) {
                                *o = *v as i16;
                            }
                        }
                    }
                    _ => {
                        let (o, stride) = match to {
                            To::Single => (&mut t.single[y * ROW + x..], ROW),
                            _ => {
                                let p = &mut self.planes[a.plane];
                                let stride = p.stride;
                                (p.from(a.x + x, a.y + y), stride)
                            }
                        };
                        for (o, v) in o.chunks_mut(stride).zip(&out) {
                            for (o, v) in o.iter_mut().zip(v) {
                                *o = (*v).clamp(0, max) as u16;
                            }
                        }
                    }
                }
            }
        }
    }
    /// Predict from a reference moved by a motion vector.
    fn motion(&mut self, a: Area, mi: &Mi, list: usize, to: To) {
        let (w, h) = (a.w, a.h);
        let (sx, sy) = if a.plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        };
        let mv = mi.mv[list];
        let depth = self.s.depth;
        let first = if depth == 12 { 5 } else { 3 };
        let filter = |kind: u8, n: usize| match (n <= 4, kind) {
            (true, 0 | 2) => 4,
            (true, 1) => 5,
            _ => (kind as usize).min(3),
        };
        let (fh, fv) = (filter(mi.filter[1], w), filter(mi.filter[0], h));
        let x = ((a.x as i64) << 4) + ((2 * mv.x as i64) >> sx);
        let y = ((a.y as i64) << 4) + ((2 * mv.y as i64) >> sy);
        let r = mi.refs[list];
        let t = &mut self.t.inter;
        let scale = match r {
            ..=0 => None,
            _ => Some(&self.scales[r as usize - 1]).filter(|s| !s.same()),
        };
        let max = (1 << depth) - 1;
        if let Some(s) = scale {
            let Some(frame) = self.refs[r as usize - 1].as_deref() else {
                return;
            };
            let start = |at: i64, scale: i64| {
                let v = (at + 8) * scale - (8 << 14);
                let r = (v.abs() + 128) >> 8;
                (if v < 0 { -r } else { r }) + 32
            };
            let (x, y) = (start(x, s.x), start(y, s.y));
            let [step_x, step_y] = s.step;
            let cols = (((w as i64 - 1) * step_x + 1023 + 1023) >> 10) as usize + 8;
            let rows = (((h as i64 - 1) * step_y + 1023) >> 10) as usize + 8;
            let at = [(x >> 10) - 3, (y >> 10) - 3];
            frame.wait(at[1] + rows as i64, a.plane);
            let source = frame.planes[a.plane].view();
            let (src, stride) = window(source, at, [cols, rows], &mut t.edge);
            let from = [x & 1023, y & 1023];
            let second = if matches!(to, To::List(_)) {
                7
            } else {
                14 - first
            };
            let mut put = |r: usize, c: usize, v: i32| match to {
                To::List(i) => t.pred[i][r * ROW + c] = v as i16,
                To::Single => t.single[r * ROW + c] = v.clamp(0, max) as u16,
                To::Picture => {
                    let p = &mut self.planes[a.plane];
                    let at = (a.y + r) * p.stride + a.x + c;
                    p.data[at] = v.clamp(0, max) as u16;
                }
            };
            for (r, line) in t.middle.chunks_mut(ROW).take(rows).enumerate() {
                let src = &src[r * stride..][..cols];
                for (c, v) in line[..w].iter_mut().enumerate() {
                    let p = from[0] + step_x * c as i64;
                    let f = &SUBPEL[fh][(p >> 6 & 15) as usize];
                    let near = &src[(p >> 10) as usize..][..8];
                    let s: i32 = f.iter().zip(near).map(|(&f, &v)| f as i32 * v as i32).sum();
                    *v = ((s + (1 << first >> 1)) >> first) as i16;
                }
            }
            for r in 0..h {
                let p = from[1] + step_y * r as i64;
                let f = &SUBPEL[fv][(p >> 6 & 15) as usize];
                let top = (p >> 10) as usize * ROW;
                for c in 0..w {
                    let s: i32 = (0..8)
                        .map(|i| f[i] as i32 * t.middle[top + i * ROW + c] as i32)
                        .sum();
                    put(r, c, (s + (1 << second >> 1)) >> second);
                }
            }
            return;
        }
        let at = [(x >> 4) - 3, (y >> 4) - 3];
        let (cx, cy) = (
            &SUBPEL[fh][(x & 15) as usize],
            &SUBPEL[fv][(y & 15) as usize],
        );
        let filters = [(x & 15 != 0).then_some(cx), (y & 15 != 0).then_some(cy)];
        let need = [w + 7, h + 7];
        let (src, stride) = if r <= 0 {
            // Intra block copy reads the picture being written.
            let p = &self.planes[a.plane];
            let p = Plane {
                data: &p.data[..],
                stride: p.stride,
                w: self.h.mi_cols * 4 >> sx,
                h: self.h.mi_rows * 4 >> sy,
            };
            copy_window(p, at, need, &mut t.edge);
            (&t.edge[..], EDGE)
        } else {
            let Some(frame) = self.refs[r as usize - 1].as_deref() else {
                return;
            };
            frame.wait(at[1] + need[1] as i64, a.plane);
            window(frame.planes[a.plane].view(), at, need, &mut t.edge)
        };
        let (put, prepare) = if self.s.depth == 8 {
            (put::<1> as Put, prepare::<1> as Prepare)
        } else {
            (put::<0> as Put, prepare::<0> as Prepare)
        };
        match to {
            To::List(i) => prepare(
                src,
                stride,
                &mut t.pred[i],
                w,
                h,
                filters,
                &mut t.middle,
                first,
            ),
            To::Single => put(
                src,
                stride,
                &mut t.single,
                ROW,
                w,
                h,
                filters,
                &mut t.middle,
                first,
                max,
            ),
            To::Picture => {
                let p = &mut self.planes[a.plane];
                let stride_out = p.stride;
                let out = p.from(a.x, a.y);
                put(
                    src,
                    stride,
                    out,
                    stride_out,
                    w,
                    h,
                    filters,
                    &mut t.middle,
                    first,
                    max,
                );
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
                            x: at * 4 >> sx,
                            w: a.w.min(step * 4 >> sx),
                            h: (a.h / 2).min(32 >> sy),
                            ..a
                        }
                    } else {
                        Area {
                            y: at * 4 >> sy,
                            h: a.h.min(step * 4 >> sy),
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

/// Reference samples starting at a position that may lie outside.
fn window<'a>(
    p: Plane<&'a [u16]>,
    at: [i64; 2],
    size: [usize; 2],
    edge: &'a mut [u16; EDGE * EDGE],
) -> (&'a [u16], usize) {
    let [x, y] = at;
    if x >= 0 && y >= 0 && x as usize + size[0] <= p.w && y as usize + size[1] <= p.h {
        return (&p.data[y as usize * p.stride + x as usize..], p.stride);
    }
    copy_window(p, at, size, edge);
    (&edge[..], EDGE)
}
/// Copy reference samples, repeating those at the borders.
fn copy_window(p: Plane<&[u16]>, at: [i64; 2], [w, h]: [usize; 2], edge: &mut [u16; EDGE * EDGE]) {
    let left = (-at[0]).clamp(0, w as i64) as usize;
    let have = (p.w as i64 - at[0].max(0)).clamp(0, (w - left) as i64) as usize;
    for (i, line) in edge.chunks_exact_mut(EDGE).take(h).enumerate() {
        let y = (at[1] + i as i64).clamp(0, p.h as i64 - 1) as usize;
        let src = &p.row(y)[..p.w];
        line[..left].fill(src[0]);
        if have > 0 {
            let from = at[0].max(0) as usize;
            line[left..left + have].copy_from_slice(&src[from..from + have]);
        }
        line[left + have..w].fill(src[p.w - 1]);
    }
}
type Filters<'a> = [Option<&'a [i16; 8]>; 2];
type Middle = [i16; EDGE * ROW];
type Put = fn(&[u16], usize, &mut [u16], usize, usize, usize, Filters, &mut Middle, u32, i32);
type Prepare = fn(&[u16], usize, &mut [i16; ROW * ROW], usize, usize, Filters, &mut Middle, u32);
#[inline(always)]
fn filter_row<const EIGHT: usize>(src: &[u16], f: &[i16; 8], out: &mut [i16], shift: u32) {
    let half = 1 << shift >> 1;
    let n = out.len();
    let src = &src[..n + 7];
    if EIGHT == 1 {
        for (x, o) in out.iter_mut().enumerate() {
            let s = &src[x..x + 8];
            let mut sum = half as i16;
            for i in 0..8 {
                sum = sum.wrapping_add(term8(s[i], f[i]));
            }
            *o = (sum >> shift) + (128 * 128 >> shift) as i16;
        }
        return;
    }
    for (x, o) in out.iter_mut().enumerate() {
        let s = &src[x..x + 8];
        let mut sum = half;
        for i in 0..8 {
            sum += f[i] as i32 * s[i] as i32;
        }
        *o = (sum >> shift) as i16;
    }
}
/// Weighted sum of 8 rows starting at the first one.
#[inline(always)]
fn filter_column<T: Copy + Into<i32>>(
    src: &[T],
    stride: usize,
    f: &[i16; 8],
    w: usize,
    mut out: impl FnMut(usize, i32),
) {
    let r: [&[T]; 8] = std::array::from_fn(|i| &src[i * stride..][..w]);
    for x in 0..w {
        let mut sum = 0;
        for i in 0..8 {
            sum += f[i] as i32 * r[i][x].into();
        }
        out(x, sum);
    }
}
/// Weighted sum of 8 rows of 8 bit samples, rounded by a shift.
#[inline(always)]
fn filter_column8(
    src: &[u16],
    stride: usize,
    f: &[i16; 8],
    w: usize,
    shift: u32,
    mut out: impl FnMut(usize, i16),
) {
    let r: [&[u16]; 8] = std::array::from_fn(|i| &src[i * stride..][..w]);
    for x in 0..w {
        let mut sum = 1i16 << shift >> 1;
        for i in 0..8 {
            sum = sum.wrapping_add(term8(r[i][x], f[i]));
        }
        out(x, (sum >> shift) + (128 * 128 >> shift) as i16);
    }
}
vectorized! {
    /// Interpolate to samples. `EIGHT` is 1 for a depth of 8 bits. `src` starts 3 samples before the block.
    fn put<const EIGHT: usize>(
        src: &[u16], stride: usize, out: &mut [u16], out_stride: usize, w: usize, h: usize,
        filters: [Option<&[i16; 8]>; 2], middle: &mut [i16; EDGE * ROW], first: u32, max: i32,
    ) {
        let inner = &src[3 * stride + 3..];
        match filters {
            [None, None] => {
                for (o, s) in out.chunks_mut(out_stride).zip(inner.chunks(stride)).take(h) {
                    o[..w].copy_from_slice(&s[..w]);
                }
            }
            [Some(f), None] => {
                let second = 7 - first;
                let half = 1 << second >> 1;
                let mut line = [0i16; ROW];
                for (o, s) in out.chunks_mut(out_stride).zip(src[3 * stride..].chunks(stride)).take(h) {
                    filter_row::<EIGHT>(s, f, &mut line[..w], first);
                    for (o, v) in o[..w].iter_mut().zip(&line[..w]) {
                        *o = ((*v as i32 + half) >> second).clamp(0, max) as u16;
                    }
                }
            }
            [None, Some(f)] => {
                for (y, o) in out.chunks_mut(out_stride).take(h).enumerate() {
                    let o = &mut o[..w];
                    if EIGHT == 1 {
                        filter_column8(&src[y * stride + 3..], stride, f, w, 7, |x, s| {
                            o[x] = s.clamp(0, 255) as u16;
                        });
                        continue;
                    }
                    filter_column(&src[y * stride + 3..], stride, f, w, |x, s| {
                        o[x] = ((s + 64) >> 7).clamp(0, max) as u16;
                    });
                }
            }
            [Some(fx), Some(fy)] => {
                for (o, s) in middle.chunks_mut(ROW).zip(src.chunks(stride)).take(h + 7) {
                    filter_row::<EIGHT>(s, fx, &mut o[..w], first);
                }
                let second = 14 - first;
                let half = 1 << second >> 1;
                for (y, o) in out.chunks_mut(out_stride).take(h).enumerate() {
                    let o = &mut o[..w];
                    filter_column(&middle[y * ROW..], ROW, fy, w, |x, s| {
                        o[x] = ((s + half) >> second).clamp(0, max) as u16;
                    });
                }
            }
        }
    }
    /// Interpolate for a compound prediction, keeping fractional bits.
    fn prepare<const EIGHT: usize>(
        src: &[u16], stride: usize, out: &mut [i16; ROW * ROW], w: usize, h: usize,
        filters: [Option<&[i16; 8]>; 2], middle: &mut [i16; EDGE * ROW], first: u32,
    ) {
        let inner = &src[3 * stride + 3..];
        let up = 7 - first;
        match filters {
            [None, None] => {
                for (o, s) in out.chunks_mut(ROW).zip(inner.chunks(stride)).take(h) {
                    for (o, v) in o[..w].iter_mut().zip(&s[..w]) {
                        *o = (*v << up) as i16;
                    }
                }
            }
            [Some(f), None] => {
                for (o, s) in out.chunks_mut(ROW).zip(src[3 * stride..].chunks(stride)).take(h) {
                    filter_row::<EIGHT>(s, f, &mut o[..w], first);
                }
            }
            [None, Some(f)] => {
                let half = 1 << first >> 1;
                for (y, o) in out.chunks_mut(ROW).take(h).enumerate() {
                    let o = &mut o[..w];
                    if EIGHT == 1 {
                        filter_column8(&src[y * stride + 3..], stride, f, w, first, |x, s| {
                            o[x] = s;
                        });
                        continue;
                    }
                    filter_column(&src[y * stride + 3..], stride, f, w, |x, s| {
                        o[x] = ((s + half) >> first) as i16;
                    });
                }
            }
            [Some(fx), Some(fy)] => {
                for (o, s) in middle.chunks_mut(ROW).zip(src.chunks(stride)).take(h + 7) {
                    filter_row::<EIGHT>(s, fx, &mut o[..w], first);
                }
                for (y, o) in out.chunks_mut(ROW).take(h).enumerate() {
                    let o = &mut o[..w];
                    filter_column(&middle[y * ROW..], ROW, fy, w, |x, s| {
                        o[x] = ((s + 64) >> 7) as i16;
                    });
                }
            }
        }
    }
    fn average(
        out: &mut [u16], stride: usize, w: usize, h: usize,
        a: &[i16; ROW * ROW], b: &[i16; ROW * ROW], weights: [i32; 2], shift: u32, max: i32,
    ) {
        let half = 1 << shift >> 1;
        let lines = a.chunks_exact(ROW).zip(b.chunks_exact(ROW));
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
        let lines = a.chunks_exact(ROW).zip(b.chunks_exact(ROW));
        for (m, (a, b)) in mask.chunks_exact_mut(ROW).zip(lines).take(h) {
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
        let lines = a.chunks_exact(ROW).zip(b.chunks_exact(ROW));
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
        for (y, (o, p)) in out.chunks_mut(stride).zip(inter.chunks_exact(ROW)).take(h).enumerate() {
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
        for (y, (o, p)) in out.chunks_mut(stride).zip(other.chunks_exact(ROW)).take(h).enumerate() {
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
            for (o, m) in out.iter_mut().zip(m.chunks_exact(2)) {
                *o = (m[0] + m[1]).div_ceil(2);
            }
        }
        _ => {
            let a = &mask[2 * y * ROW..][..2 * w];
            let b = &mask[(2 * y + 1) * ROW..][..2 * w];
            for ((o, a), b) in out.iter_mut().zip(a.chunks_exact(2)).zip(b.chunks_exact(2)) {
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
