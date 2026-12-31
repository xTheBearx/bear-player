//! Constrained directional enhancement (section 7.15 of the specification).
use super::block::Mi;
use super::header::{Header, Sequence};
use super::tables::{CDEF_DIRECTIONS, CDEF_UV_DIR};
use crate::planar::Plane;
use crate::pool::Writer;
use crate::simd::vectorized;
use std::ops::Range;

/// Marks samples that must not be used.
const OUTSIDE: u16 = u16::MAX;
const ROW: usize = 16;

/// Filter some lines, a multiple of 8, from `src` to `out`, which starts as a
/// copy of it.
#[allow(clippy::too_many_arguments)]
pub fn filter(
    s: &Sequence,
    h: &Header,
    src: &[Plane<Writer<u16>>; 3],
    out: &mut [&mut Plane<Writer<u16>>],
    mi: &[Mi],
    stride: usize,
    index: &[i8],
    lines: Range<usize>,
) {
    let up = s.depth - 8;
    for (i, (p, o)) in src.iter().zip(&mut *out).enumerate().take(s.planes()) {
        let sy = if i > 0 { s.sy } else { 0 };
        let range = (lines.start >> sy) * p.stride..(lines.end >> sy) * p.stride;
        let n = range.len();
        o.data.from(range.start)[..n].copy_from_slice(&p.data[range])
    }
    for row in (lines.start / 4..lines.end / 4).step_by(2) {
        for col in (0..h.mi_cols).step_by(2) {
            let i = index[row / 16 * stride.div_ceil(16) + col / 16];
            let at = row * stride + col;
            let skip = [0, 1, stride, stride + 1].iter().all(|d| mi[at + d].skip);
            if i < 0 || skip {
                continue;
            }
            let strength = h.cdef_strength[i as usize];
            if strength == [[0; 2]; 2] {
                continue;
            }
            let (dir, variance) = direction(
                &src[0].data[row * 4 * src[0].stride + col * 4..],
                src[0].stride,
                up as u32,
            );
            for plane in 0..s.planes() {
                let (sx, sy) = if plane > 0 { (s.sx, s.sy) } else { (0, 0) };
                let [pri, sec] = strength[(plane > 0) as usize];
                let turn = match (pri, plane) {
                    (0, _) => 0,
                    (_, 0) => dir,
                    _ => CDEF_UV_DIR[sx][sy][dir] as usize,
                };
                let mut pri = pri << up;
                if plane == 0 {
                    let v = variance >> 6;
                    let v = if v > 0 { v.ilog2().min(12) as i32 } else { 0 };
                    pri = if variance > 0 {
                        (pri * (4 + v) + 8) >> 4
                    } else {
                        0
                    };
                }
                let sec = sec << up;
                if pri == 0 && sec == 0 {
                    continue;
                }
                let damping = h.cdef_damping + up as i32 - (plane > 0) as i32;
                let p = &src[plane];
                let (x, y) = ((col * 4) >> sx, (row * 4) >> sy);
                let (w, height) = (8 >> sx, 8 >> sy);
                let full = [(h.mi_cols * 4) >> sx, (h.mi_rows * 4) >> sy];
                let f = Filter {
                    pri,
                    sec,
                    pri_shift: shift(damping, pri),
                    sec_shift: shift(damping, sec),
                    odd: (pri >> up & 1) as usize,
                    dir: turn,
                };
                let o = &mut out[plane];
                let out_stride = o.stride;
                let o = o.from(x, y);
                let inside = x >= 2 && y >= 2 && x + w + 2 <= full[0] && y + height + 2 <= full[1];
                if inside {
                    let from = &p.data[(y - 2) * p.stride + x - 2..];
                    block(from, p.stride, o, out_stride, w, height, f);
                } else {
                    let mut edge = [OUTSIDE; ROW * 12];
                    let (left, right) = (x.saturating_sub(2), (x + w + 2).min(full[0]));
                    for line in y.saturating_sub(2)..(y + height + 2).min(full[1]) {
                        edge[(line + 2 - y) * ROW + left + 2 - x..][..right - left]
                            .copy_from_slice(&p.row(line)[left..right]);
                    }
                    block(&edge, ROW, o, out_stride, w, height, f);
                }
            }
        }
    }
}
fn shift(damping: i32, strength: i32) -> u32 {
    if strength == 0 {
        0
    } else {
        (damping - strength.ilog2() as i32).max(0) as u32
    }
}
#[derive(Clone, Copy)]
struct Filter {
    pri: i32,
    sec: i32,
    pri_shift: u32,
    sec_shift: u32,
    odd: usize,
    dir: usize,
}
vectorized! {
    /// Main direction of an 8x8 block and how much it stands out.
    fn direction(src: &[u16], stride: usize, up: u32) -> (usize, i32) {
        let mut partial = [[0i32; 16]; 8];
        for i in 0..8 {
            let line: &[u16; 8] = src[i * stride..][..8].try_into().unwrap();
            let line = line.map(|v| (v >> up) as i32 - 128);
            for (j, x) in line.into_iter().enumerate() {
                partial[0][i + j] += x;
                partial[1][i + j / 2] += x;
                partial[2][i] += x;
                partial[3][3 + i - j / 2] += x;
                partial[4][7 + i - j] += x;
                partial[5][3 - i / 2 + j] += x;
                partial[6][j] += x;
                partial[7][i / 2 + j] += x;
            }
        }
        const DIV: [i32; 9] = [0, 840, 420, 280, 210, 168, 140, 120, 105];
        let mut cost = [0; 8];
        for d in [2, 6] {
            cost[d] = partial[d][..8].iter().map(|v| v * v).sum::<i32>() * DIV[8];
        }
        for d in [0, 4] {
            let p = &partial[d];
            cost[d] = p[7] * p[7] * DIV[8]
                + (0..7).map(|i| (p[i] * p[i] + p[14 - i] * p[14 - i]) * DIV[i + 1]).sum::<i32>();
        }
        for d in [1, 3, 5, 7] {
            let p = &partial[d];
            cost[d] = p[3..8].iter().map(|v| v * v).sum::<i32>() * DIV[8]
                + (0..3)
                    .map(|i| (p[i] * p[i] + p[10 - i] * p[10 - i]) * DIV[2 * i + 2])
                    .sum::<i32>();
        }
        let (mut best, mut dir) = (0, 0);
        for (i, &c) in cost.iter().enumerate() {
            if c > best {
                (best, dir) = (c, i);
            }
        }
        (dir, (best - cost[(dir + 4) & 7]) >> 10)
    }
    /// Filter a block whose source starts two rows and columns before it.
    fn block(src: &[u16],
        stride: usize,
        out: &mut [u16], out_stride: usize, w: usize, h: usize, f: Filter) {
        if w == 8 {
            lines::<8>(src, stride, out, out_stride, h, f);
        } else {
            lines::<4>(src, stride, out, out_stride, h, f);
        }
    }
}
/// Differences of a line from another one, limited by a strength and faded out
/// where they are large. Also keep track of the range of samples.
#[inline(always)]
fn tap<const W: usize>(
    line: &[u16],
    centre: &[u16; W],
    [weight, strength]: [i16; 2],
    shift: u32,
    sum: &mut [i16; W],
    range: &mut [[u16; W]; 2],
) {
    let line: &[u16; W] = line[..W].try_into().unwrap();
    let [low, high] = range;
    for i in 0..W {
        let v = if line[i] == OUTSIDE {
            centre[i]
        } else {
            line[i]
        };
        low[i] = low[i].min(v);
        high[i] = high[i].max(v);
        let diff = v as i16 - centre[i] as i16;
        let size = diff.abs();
        let kept = size.min((strength - (size >> shift)).max(0));
        sum[i] += weight * if diff < 0 { -kept } else { kept };
    }
}
#[inline(always)]
fn lines<const W: usize>(
    src: &[u16],
    stride: usize,
    out: &mut [u16],
    out_stride: usize,
    h: usize,
    f: Filter,
) {
    const TAPS: [[i16; 2]; 2] = [[4, 2], [3, 3]];
    let step = |dir: usize, k: usize| {
        let [dy, dx] = CDEF_DIRECTIONS[dir & 7][k];
        dy as isize * stride as isize + dx as isize
    };
    // Steps, weight, strength and shift of up to six pairs of taps.
    let mut taps = [(0, [0; 2], 0); 6];
    let mut n = 0;
    for k in 0..2 {
        if f.pri > 0 {
            taps[n] = (
                step(f.dir, k),
                [TAPS[f.odd][k], f.pri as i16],
                f.pri_shift & 15,
            );
            n += 1;
        }
        if f.sec > 0 {
            for turn in [2, 6] {
                let weight = [2 - k as i16, f.sec as i16];
                taps[n] = (step(f.dir + turn, k), weight, f.sec_shift & 15);
                n += 1;
            }
        }
    }
    for y in 0..h {
        let at = (y + 2) * stride + 2;
        let centre: [u16; W] = src[at..][..W].try_into().unwrap();
        let mut sum = [0i16; W];
        let mut range = [centre; 2];
        for &(d, weight, shift) in &taps[..n] {
            for d in [d, -d] {
                let line = &src[at.wrapping_add_signed(d)..];
                tap(line, &centre, weight, shift, &mut sum, &mut range);
            }
        }
        let [low, high] = range;
        let out = &mut out[y * out_stride..][..W];
        for i in 0..W {
            let s = sum[i];
            let v = centre[i] as i16 + ((8 + s - (s < 0) as i16) >> 4);
            out[i] = v.clamp(low[i] as i16, high[i] as i16) as u16;
        }
    }
}
