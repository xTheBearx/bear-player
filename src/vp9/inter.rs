//! Motion compensation (section 8.5.2).
use super::block::{Mi, Mv, Tile};
use super::tables::*;
use crate::planar::Plane;
use crate::simd::vectorized;

/// Length of lines of intermediate samples.
const ROW: usize = 64;
/// Size of the largest block with the samples around it used by filters.
const EDGE: usize = 64 + 8;
/// Most lines needed when the reference is five times as large.
const TALL: usize = (63 * 80 + 15) / 16 + 8;

pub struct Buffers {
    middle: [u16; EDGE * ROW],
    edge: [u16; EDGE * EDGE],
    tall: Vec<u16>,
}
impl Default for Buffers {
    fn default() -> Self {
        Self {
            middle: [0; EDGE * ROW],
            edge: [0; EDGE * EDGE],
            tall: vec![],
        }
    }
}
/// Size of a reference relative to the frame, in units of 1 / 16384.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    x: i64,
    y: i64,
}
impl Scale {
    /// References may be from half to 16 times smaller.
    pub fn new(frame: [usize; 2], reference: [usize; 2]) -> Option<Self> {
        let ok = |a: usize, b: usize| 2 * a >= b && a <= 16 * b;
        let of = |a: usize, b: usize| ((b << 14) / a) as i64;
        (ok(frame[0], reference[0]) && ok(frame[1], reference[1])).then(|| Self {
            x: of(frame[0], reference[0]),
            y: of(frame[1], reference[1]),
        })
    }
    fn same(self) -> bool {
        self.x == 1 << 14 && self.y == 1 << 14
    }
}
/// Vector of a chroma block covering several luma blocks.
fn average(v: &[Mv]) -> Mv {
    let n = v.len() as i32;
    let of = |f: fn(&Mv) -> i16| {
        let sum: i32 = v.iter().map(|v| f(v) as i32).sum();
        ((sum + if sum < 0 { -n / 2 } else { n / 2 }) / n) as i16
    };
    Mv {
        y: of(|v| v.y),
        x: of(|v| v.x),
    }
}
/// Limits of vectors in 1/16 samples, so that blocks stay near the picture.
struct Range {
    x: [i32; 2],
    y: [i32; 2],
}
/// Predict all planes of a block.
pub fn predict(t: &mut Tile, m: &Mi, row: usize, col: usize) -> Option<()> {
    let h = t.h;
    let (wide, high) = (
        WIDE[m.size as usize] as usize,
        HIGH[m.size as usize] as usize,
    );
    let filter = &TAPS[(m.filter as usize & 3) * 16..][..16];
    for plane in 0..3 {
        let (sx, sy) = h.format.sub(plane);
        let (bw, bh) = ((8 * wide) >> sx, (8 * high) >> sy);
        let (x, y) = ((8 * col) >> sx, (8 * row) >> sy);
        let limit = |at: usize, size: usize, all: usize, s: usize| {
            let from = -((at * 128) as i32) >> s;
            let to = ((all as i32 - size as i32 - at as i32) * 128) >> s;
            let spare = (4 + ((8 * size) >> s) as i32) << 4;
            [from - spare, (to + spare - 16).max(from - spare)]
        };
        let range = Range {
            x: limit(col, wide, h.cols, sx),
            y: limit(row, high, h.rows, sy),
        };
        for (i, &r) in m.refs.iter().enumerate() {
            if r == 0 {
                break;
            }
            let r = r as usize - 1;
            let scale = t.w.scales[r]?;
            let source = &t.refs[r].as_ref()?.planes[plane];
            let mut go = |x: usize, y: usize, w: usize, high: usize, mv: Mv| {
                let mv = [
                    ((mv.x as i32 * 2) >> sx).clamp(range.x[0], range.x[1]),
                    ((mv.y as i32 * 2) >> sy).clamp(range.y[0], range.y[1]),
                ];
                let place = Place {
                    at: [x, y],
                    size: [w, high],
                    second: i == 1,
                    max: (1 << h.format.depth) - 1,
                };
                let out = &mut t.w.planes[plane];
                if scale.same() {
                    block(source, out, place, mv, filter, &mut t.w.buffers);
                } else {
                    let luma = [x << sx, y << sy];
                    scaled(
                        source,
                        out,
                        place,
                        luma,
                        mv,
                        scale,
                        filter,
                        &mut t.w.buffers,
                    );
                }
            };
            let mv = &m.mv[i];
            if m.size >= BLOCK_8X8 {
                go(x, y, bw, bh, mv[0]);
                continue;
            }
            for by in 0..bh / 4 {
                for bx in 0..bw / 4 {
                    let b = by * (bw / 4) + bx;
                    let mv = match (sx, sy) {
                        (0, 0) => mv[b],
                        (0, _) => average(&[mv[b], mv[b + 2]]),
                        // The second block averages the ones in the middle.
                        (_, 0) => average(&[mv[b], mv[b + 1]]),
                        _ => average(mv),
                    };
                    go(x + 4 * bx, y + 4 * by, 4, 4, mv);
                }
            }
        }
    }
    Some(())
}
/// Samples to predict, and whether to average with the first prediction.
#[derive(Clone, Copy)]
struct Place {
    at: [usize; 2],
    size: [usize; 2],
    second: bool,
    max: i32,
}
fn block(
    source: &Plane,
    out: &mut Plane,
    p: Place,
    mv: [i32; 2],
    filter: &[[i16; 8]],
    b: &mut Buffers,
) {
    let [w, h] = p.size;
    let x = p.at[0] as isize + (mv[0] >> 4) as isize - 3;
    let y = p.at[1] as isize + (mv[1] >> 4) as isize - 3;
    let filters = [mv[0], mv[1]].map(|v| match v as usize & 15 {
        0 => None,
        v => Some(&filter[v]),
    });
    let inside =
        x >= 0 && y >= 0 && x as usize + w + 7 <= source.w && y as usize + h + 7 <= source.h;
    let (src, stride) = if inside {
        (
            &source.data[y as usize * source.stride + x as usize..],
            source.stride,
        )
    } else {
        copy_window(source, [x, y], [w + 7, h + 7], &mut b.edge);
        (&b.edge[..], EDGE)
    };
    let stride_out = out.stride;
    let out = out.from(p.at[0], p.at[1]);
    let middle = &mut b.middle;
    if p.second {
        filter_block::<1>(src, stride, out, stride_out, w, h, filters, middle, p.max);
    } else {
        filter_block::<0>(src, stride, out, stride_out, w, h, filters, middle, p.max);
    }
}
/// Copy samples, repeating the outermost ones around the picture.
fn copy_window(p: &Plane, [x, y]: [isize; 2], [w, h]: [usize; 2], out: &mut [u16]) {
    let last = p.w as isize - 1;
    for (i, o) in out.chunks_mut(EDGE).take(h).enumerate() {
        let line = &p.row((y + i as isize).clamp(0, p.h as isize - 1) as usize)[..p.w];
        let before = (-x).clamp(0, w as isize) as usize;
        let after = (x + w as isize - 1 - last).clamp(0, w as isize) as usize;
        o[..before].fill(line[0]);
        o[w - after..w].fill(line[last as usize]);
        if before + after < w {
            let from = (x + before as isize) as usize;
            let n = w - before - after;
            o[before..][..n].copy_from_slice(&line[from..][..n]);
        }
    }
}
#[inline(always)]
fn finish<const AVERAGE: usize>(o: &mut u16, sum: i32, max: i32) {
    let v = ((sum + 64) >> 7).clamp(0, max);
    *o = if AVERAGE == 1 {
        (*o as i32 + v + 1) >> 1
    } else {
        v
    } as u16;
}
/// Filter along a line of `out.len()` samples.
#[inline(always)]
fn along<const AVERAGE: usize>(src: &[u16], f: &[i16; 8], out: &mut [u16], max: i32) {
    let src = &src[..out.len() + 7];
    for (o, s) in out.iter_mut().zip(src.windows(8)) {
        let s: &[u16; 8] = s.try_into().unwrap();
        let mut sum = 0;
        for k in 0..8 {
            sum += s[k] as i16 as i32 * f[k] as i32;
        }
        finish::<AVERAGE>(o, sum, max);
    }
}
/// Filter across 8 lines.
#[inline(always)]
fn across<const AVERAGE: usize>(
    src: &[u16],
    stride: usize,
    f: &[i16; 8],
    out: &mut [u16],
    max: i32,
) {
    let w = out.len();
    let s: [&[u16]; 8] = std::array::from_fn(|k| &src[k * stride..][..w]);
    for (x, o) in out.iter_mut().enumerate() {
        let mut sum = 0;
        for k in 0..8 {
            sum += s[k][x] as i16 as i32 * f[k] as i32;
        }
        finish::<AVERAGE>(o, sum, max);
    }
}
vectorized! {
    /// Interpolate a block. `src` starts 3 samples before it both ways.
    fn filter_block<const AVERAGE: usize>(
        src: &[u16], stride: usize, out: &mut [u16], out_stride: usize, w: usize, h: usize,
        filters: [Option<&[i16; 8]>; 2], middle: &mut [u16; EDGE * ROW], max: i32,
    ) {
        match filters {
            [None, None] => {
                let src = &src[3 * stride + 3..];
                for (o, s) in out.chunks_mut(out_stride).zip(src.chunks(stride)).take(h) {
                    if AVERAGE == 1 {
                        for (o, s) in o[..w].iter_mut().zip(&s[..w]) {
                            *o = (*o + *s + 1) >> 1;
                        }
                    } else {
                        o[..w].copy_from_slice(&s[..w]);
                    }
                }
            }
            [Some(f), None] => {
                let src = src[3 * stride..].chunks(stride);
                for (o, s) in out.chunks_mut(out_stride).zip(src).take(h) {
                    along::<AVERAGE>(s, f, &mut o[..w], max);
                }
            }
            [None, Some(f)] => {
                for (y, o) in out.chunks_mut(out_stride).take(h).enumerate() {
                    across::<AVERAGE>(&src[y * stride + 3..], stride, f, &mut o[..w], max);
                }
            }
            [Some(fx), Some(fy)] => {
                for (o, s) in middle.chunks_mut(ROW).zip(src.chunks(stride)).take(h + 7) {
                    along::<0>(s, fx, &mut o[..w], max);
                }
                for (y, o) in out.chunks_mut(out_stride).take(h).enumerate() {
                    across::<AVERAGE>(&middle[y * ROW..], ROW, fy, &mut o[..w], max);
                }
            }
        }
    }
}
/// Predict from a reference of another size.
#[allow(clippy::too_many_arguments)]
fn scaled(
    source: &Plane,
    out: &mut Plane,
    p: Place,
    luma: [usize; 2],
    mv: [i32; 2],
    scale: Scale,
    filter: &[[i16; 8]],
    b: &mut Buffers,
) {
    let [w, h] = p.size;
    let start = |at: usize, luma: usize, mv: i32, s: i64| {
        let base = (at as i64 * s) >> 14;
        let fraction = ((16 * luma as i64 * s) >> 14) & 15;
        (base << 4) + ((mv as i64 * s) >> 14) + fraction
    };
    let (step_x, step_y) = ((16 * scale.x) >> 14, (16 * scale.y) >> 14);
    let x = start(p.at[0], luma[0], mv[0], scale.x);
    let y = start(p.at[1], luma[1], mv[1], scale.y);
    let lines = ((((h as i64 - 1) * step_y + 15) >> 4) + 8) as usize;
    b.tall.resize(TALL * ROW, 0);
    let (last_x, last_y) = (source.w as i64 - 1, source.h as i64 - 1);
    for (r, o) in b.tall.chunks_mut(ROW).take(lines).enumerate() {
        let line = source.row(((y >> 4) + r as i64 - 3).clamp(0, last_y) as usize);
        for (c, o) in o[..w].iter_mut().enumerate() {
            let at = x + step_x * c as i64;
            let f = &filter[at as usize & 15];
            let mut sum = 0;
            for (k, f) in f.iter().enumerate() {
                let s = line[((at >> 4) + k as i64 - 3).clamp(0, last_x) as usize];
                sum += s as i32 * *f as i32;
            }
            finish::<0>(o, sum, p.max);
        }
    }
    let stride = out.stride;
    let lines = out.from(p.at[0], p.at[1]).chunks_mut(stride);
    for (r, o) in lines.take(h).enumerate() {
        let at = (y & 15) + step_y * r as i64;
        let f = &filter[at as usize & 15];
        let src = &b.tall[(at >> 4) as usize * ROW..];
        if p.second {
            across::<1>(src, ROW, f, &mut o[..w], p.max);
        } else {
            across::<0>(src, ROW, f, &mut o[..w], p.max);
        }
    }
}
