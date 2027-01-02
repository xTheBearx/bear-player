//! Loop filter (section 8.8).
use super::block::{Mi, ZERO};
use super::header::Header;
use super::tables::*;
use crate::planar::Plane;
use crate::pool::Writer;
use crate::simd::{load, store, transpose, vectorized};

/// Limits for each filter level.
#[derive(Clone, Copy, Default)]
struct Limits {
    inner: i16,
    outer: i16,
    high: i16,
}
fn limits(sharp: i32, depth: usize) -> [Limits; 64] {
    std::array::from_fn(|level| {
        let level = level as i32;
        let shift = (sharp > 0) as i32 + (sharp > 4) as i32;
        let mut inner = level >> shift;
        if sharp > 0 {
            inner = inner.min(9 - sharp);
        }
        let inner = inner.max(1);
        let up = depth - 8;
        Limits {
            inner: (inner << up) as i16,
            outer: ((2 * (level + 2) + inner) << up) as i16,
            high: (level >> 4 << up) as i16,
        }
    })
}
/// Filters a frame, one row of superblocks after the other.
pub struct Filter<'a> {
    h: &'a Header,
    limits: [Limits; 64],
}
impl<'a> Filter<'a> {
    pub fn new(h: &'a Header) -> Self {
        let limits = limits(h.sharp, h.format.depth);
        Self { h, limits }
    }
    /// Filter the transform and prediction edges of a superblock row, given
    /// in units of 8 samples. Changes up to 8 lines of each plane above it.
    pub fn row(&self, planes: &mut [Plane<Writer<u16>>; 3], mi: &[Mi], row: usize) {
        let h = self.h;
        if !h.filtered {
            return;
        }
        for col in (0..h.cols).step_by(8) {
            for (plane, p) in planes.iter_mut().enumerate() {
                let stride = p.stride;
                let (data, start) = p.data.tail();
                let to = Out {
                    data,
                    start,
                    stride,
                };
                superblock(h, to, mi, [row, col], plane, &self.limits);
            }
        }
    }
}
/// The unfinished part of a plane and where it starts.
struct Out<'a> {
    data: &'a mut [u16],
    start: usize,
    stride: usize,
}
vectorized! {
    /// Filter the vertical (pass 0) and then the horizontal edges of 64x64 luma
    /// samples.
    fn superblock(
        h: &Header,
        p: Out,
        mi: &[Mi],
        at: [usize; 2],
        plane: usize,
        limits: &[Limits; 64],
    ) {
        let [row, col] = at;
        let (sx, sy) = h.format.sub(plane);
        let Out { data, start, stride } = p;
        for pass in 0..2 {
            let sub = [sx, sy][pass];
            // Work in units of 8x8 samples of the plane, each with two edges.
            for y in (0..8).step_by(1 << sy) {
                let r = row + y;
                if r >= h.rows {
                    break;
                }
                for x in (0..8).step_by(1 << sx) {
                    let c = col + x;
                    if c >= h.cols {
                        break;
                    }
                    let m = &mi[r * h.cols + c];
                    let moving = m.mode >= super::block::NEAREST && m.mode != ZERO;
                    let level =
                        h.levels[m.segment as usize & 7][m.refs[0] as usize & 3][moving as usize];
                    if level == 0 {
                        continue;
                    }
                    let mut tx = m.tx as usize;
                    if plane > 0 {
                        tx = if m.size < BLOCK_8X8 {
                            0
                        } else {
                            let w = (WIDE[m.size as usize] as usize * 2) >> sx;
                            let high = (HIGH[m.size as usize] as usize * 2) >> sy;
                            tx.min(w.min(high).max(1).ilog2() as usize)
                        };
                    }
                    // Position along the filter direction in units of 8 luma samples.
                    let (at, last) = [(c, h.cols - 1), (r, h.rows - 1)][pass];
                    let side =
                        [WIDE, HIGH][pass][if sub == 1 { m.size.max(6) } else { m.size } as usize];
                    let inside = !m.skip || !m.inter();
                    let origin = ((r * 8) >> sy) * stride + ((c * 8) >> sx);
                    for half in 0..2 {
                        // Edges are 4 samples apart.
                        let edge = ((at & 7) >> sub) * 2 + half;
                        if at == 0 && half == 0 {
                            continue;
                        }
                        let block_edge = half == 0 && at & (side as usize - 1) == 0;
                        let mut tx_edge = edge & ((1 << tx) - 1) == 0;
                        if pass == 1 && sx == 1 && h.cols & 1 == 1 && half == 1 && c + 1 >= h.cols {
                            tx_edge = false;
                        }
                        // The second edge can be below or right of the picture.
                        if half == 1 && sub == 1 && at + 1 > last {
                            continue;
                        }
                        if !(block_edge || tx_edge && inside) {
                            continue;
                        }
                        let mut size = tx.min(2);
                        if tx == 0 && edge & 7 == 0 {
                            size = 1;
                        }
                        if sub == 1 && size == 2 && at == last {
                            size = 1;
                        }
                        let step = if pass == 0 { 1 } else { stride };
                        let at = origin + half * 4 * step - start;
                        let l = limits[level as usize & 63];
                        if pass == 0 {
                            vertical(data, (at,stride), (size,l), h.format.depth);
                        } else {
                            horizontal(data, (at,stride), (size,l), h.format.depth);
                        }
                    }
                }
            }
        }
    }
}
/// Samples of 8 lines at one distance from an edge.
type L = [i16; 8];
#[inline(always)]
fn zip(a: L, b: L, f: impl Fn(i16, i16) -> i16) -> L {
    let mut o = a;
    for (o, b) in o.iter_mut().zip(b) {
        *o = f(*o, b);
    }
    o
}
/// Largest difference seen by each line.
#[inline(always)]
fn spread(high: L, a: L, b: L) -> L {
    zip(high, zip(a, b, |a, b| (a - b).abs()), i16::max)
}
/// All bits set where the first value is not above the second.
#[inline(always)]
fn within(a: L, limit: i16) -> L {
    a.map(|v| -((v <= limit) as i16))
}
#[inline(always)]
fn select(mask: L, a: L, b: L) -> L {
    let mut o = b;
    for i in 0..8 {
        o[i] = (a[i] & mask[i]) | (b[i] & !mask[i]);
    }
    o
}
#[inline(always)]
fn any(mask: L) -> bool {
    mask.iter().fold(0, |a, b| a | b) != 0
}
#[inline(always)]
fn all(mask: L) -> bool {
    mask.iter().fold(-1, |a, b| a & b) == -1
}

#[inline(always)]
fn thresholds(s: &[L; 16], l: Limits) -> (L, L) {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = [s[4], s[5], s[6], s[7], s[8], s[9], s[10], s[11]];
    let inner = spread(spread([0; 8], p1, p0), q1, q0);
    let near = spread(spread(inner, p2, p1), q2, q1);
    let near = spread(spread(near, p3, p2), q3, q2);
    let across = zip(
        zip(p0, q0, |a, b| (a - b).abs() * 2),
        zip(p1, q1, |a, b| (a - b).abs() >> 1),
        |a, b| a + b,
    );
    let on = zip(within(near, l.inner), within(across, l.outer), |a, b| a & b);
    (inner, on)
}
#[inline(always)]
fn flat_masks(s: &[L; 16], size: usize, depth: usize, (inner, on): (L, L)) -> (L, L) {
    let [p3, p2, p0, q0, q2, q3] = [s[4], s[5], s[7], s[8], s[10], s[11]];
    let one = 1 << (depth - 8);
    let mut flat = [0; 8];
    if size > 0 {
        let d = spread(spread(inner, p2, p0), q2, q0);
        let d = spread(spread(d, p3, p0), q3, q0);
        flat = zip(within(d, one), on, |a, b| a & b);
    }
    let mut flat2 = [0; 8];
    if size > 1 && any(flat) {
        let mut d = [0; 8];
        for i in 0..4 {
            d = spread(spread(d, s[i], p0), s[15 - i], q0);
        }
        flat2 = zip(within(d, one), flat, |a, b| a & b);
    }

    (flat, flat2)
}
#[inline(always)]
fn narrow(s: &mut [L; 16], depth: usize, high: L, on: L) {
    let [p1, p0, q0, q1] = [s[6], s[7], s[8], s[9]];
    let low = -(1i16 << (depth - 1));
    let clamp = |v: i16| v.clamp(low, -low - 1);
    for i in 0..8 {
        let [p1, p0, q0, q1] = [p1[i] + low, p0[i] + low, q0[i] + low, q1[i] + low];
        // Zero where the samples next to the edge vary much.
        let calm = high[i];
        let f = clamp(p1 - q1) & !calm;
        let f = clamp(f + 3 * (q0 - p0)) & on[i];
        let (f1, f2) = (clamp(f + 4) >> 3, clamp(f + 3) >> 3);
        let f3 = ((f1 + 1) >> 1) & calm;
        s[6][i] = clamp(p1 + f3) - low;
        s[7][i] = clamp(p0 + f2) - low;
        s[8][i] = clamp(q0 - f1) - low;
        s[9][i] = clamp(q1 - f3) - low;
    }
}
/// Filter 8 lines of 8 samples on each side of an edge between s[7] and s[8].
/// Returns how many samples on each side may have changed.
#[inline(always)]
fn smooth(s: &mut [L; 16], size: usize, l: Limits, depth: usize) -> usize {
    let (inner, on) = thresholds(s, l);
    if !any(on) {
        return 0;
    }

    let (flat, flat2) = flat_masks(s, size, depth, (inner, on));
    let old = *s;
    if !all(flat) {
        narrow(s, depth, within(inner, l.high), on);
    }
    if !any(flat) {
        return 2;
    }
    // A lane taking the longer filter never needs the shorter result.
    if any(zip(flat, flat2, |a, b| a & !b)) {
        wide::<3>(s, &old, flat);
    }
    if any(flat2) {
        wide::<7>(s, &old, flat2);
        return 7;
    }
    3
}
/// Average the 2 * N + 2 nearest samples, with the outermost repeated.
#[inline(always)]
fn wide<const N: usize>(s: &mut [L; 16], old: &[L; 16], mask: L) {
    let first = 7 - N;
    let last = 8 + N;
    let shift = (N + 1).ilog2() + 1;
    // Start with the central samples common to both windows, plus rounding.
    // Even at 12 bits the largest numerator is 16 * 4095 + 8.
    let mut left = [(N + 1) as u16; 8];
    for row in &old[first + 1..last] {
        for (v, &x) in left.iter_mut().zip(row) {
            *v += x as u16;
        }
    }
    // Slide outwards in pairs. Each window gains its outermost sample
    // and loses one sample from the opposite side.
    let mut right = left;
    for d in 0..N {
        let (i, j) = (7 - d, 8 + d);
        let (mut p, mut q) = ([0; 8], [0; 8]);
        for k in 0..8 {
            left[k] += old[first][k] as u16;
            right[k] += old[last][k] as u16;
            p[k] = ((left[k] + old[i][k] as u16) >> shift) as i16;
            q[k] = ((right[k] + old[j][k] as u16) >> shift) as i16;
            left[k] -= old[last - 1 - d][k] as u16;
            right[k] -= old[first + 1 + d][k] as u16;
        }
        s[i] = select(mask, p, s[i]);
        s[j] = select(mask, q, s[j]);
    }
}
#[inline(always)]
fn horizontal(
    data: &mut [u16],
    (at, stride): (usize, usize),
    (size, l): (usize, Limits),
    depth: usize,
) {
    let reach = if size > 1 { 8 } else { 4 };
    let mut s = [[0; 8]; 16];
    for i in 8 - reach..8 + reach {
        let line = &data[at + i * stride - 8 * stride..][..8];
        for (o, v) in s[i].iter_mut().zip(line) {
            *o = *v as i16;
        }
    }
    let n = smooth(&mut s, size, l, depth);
    for i in 8 - n..8 + n {
        let line = &mut data[at + i * stride - 8 * stride..][..8];
        for (o, v) in line.iter_mut().zip(s[i]) {
            *o = v as u16;
        }
    }
}
#[inline(always)]
fn vertical(
    data: &mut [u16],
    (at, stride): (usize, usize),
    (size, l): (usize, Limits),
    depth: usize,
) {
    let mut s = [[0; 8]; 16];
    if size < 2 {
        let data = &mut data[at - 4..];
        s[4..12].copy_from_slice(&transpose(load(data, stride)));
        if smooth(&mut s, size, l, depth) > 0 {
            store(data, stride, transpose(s[4..12].try_into().unwrap()));
        }
        return;
    }
    let data = &mut data[at - 8..];
    s[..8].copy_from_slice(&transpose(load(data, stride)));
    s[8..].copy_from_slice(&transpose(load(&data[8..], stride)));
    let n = smooth(&mut s, size, l, depth);
    store_vertical(data, stride, &s, n)
}
#[inline(always)]
fn store_vertical(data: &mut [u16], stride: usize, s: &[L; 16], n: usize) {
    if n > 3 {
        store(data, stride, transpose(s[..8].try_into().unwrap()));
        store(
            &mut data[8..],
            stride,
            transpose(s[8..].try_into().unwrap()),
        );
    } else if n > 0 {
        store(
            &mut data[4..],
            stride,
            transpose(s[4..12].try_into().unwrap()),
        );
    }
}

#[test]
fn smooth_filters_select_reach_at_each_depth() {
    for depth in [8, 10, 12] {
        let l = limits(0, depth)[20];
        for (size, reach) in [(0, 2), (1, 3), (2, 7)] {
            let mut samples = [[1i16 << (depth - 1); 8]; 16];
            let old = samples;
            assert_eq!(smooth(&mut samples, size, l, depth), reach);
            assert_eq!(samples, old);
        }
    }
}

#[cfg(test)]
fn check_wide<const N: usize>(old: &[L; 16], mask: L) {
    let (first, last) = (7 - N, 8 + N);
    let mut actual = [[-1; 8]; 16];
    let mut want = actual;
    wide::<N>(&mut actual, old, mask);
    for i in first + 1..last {
        for (k, &on) in mask.iter().enumerate() {
            if on == 0 {
                continue;
            }
            let mut sum = old[i][k] as usize;
            for j in 0..=2 * N {
                let at = (i + j).saturating_sub(N).clamp(first, last);
                sum += old[at][k] as usize;
            }
            want[i][k] = ((sum + N + 1) / (2 * N + 2)) as i16;
        }
    }
    assert_eq!(actual, want);
}

#[test]
fn wide_filter_matches_literal_averages_and_leaves_masked_lanes_alone() {
    for depth in [8, 10, 12] {
        let max = (1 << depth) - 1;
        for seed in 0..16 {
            let samples = std::array::from_fn(|i| {
                std::array::from_fn(|k| ((i * 301 + k * 103 + seed * 97) as i16) & max)
            });
            for mask in [[-1; 8], [-1, 0, -1, -1, 0, 0, -1, 0]] {
                check_wide::<3>(&samples, mask);
                check_wide::<7>(&samples, mask);
            }
        }
        check_wide::<7>(&[[max; 8]; 16], [-1; 8]);
    }
}
