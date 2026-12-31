//! Inverse transforms (section 7.13 of the specification).
use super::residual::Unit;
use super::tables::*;
use crate::simd::vectorized;

pub const IDTX: u8 = 9;
/// Eight independent transforms side by side.
#[derive(Clone, Copy, Default)]
#[repr(align(32))]
struct V([i32; 8]);
impl V {
    #[inline(always)]
    fn map(self, f: impl Fn(i32) -> i32) -> Self {
        let mut o = self;
        for v in &mut o.0 {
            *v = f(*v);
        }
        o
    }
    #[inline(always)]
    fn zip(self, b: Self, f: impl Fn(i32, i32) -> i32) -> Self {
        let mut o = self;
        for (v, b) in o.0.iter_mut().zip(b.0) {
            *v = f(*v, b);
        }
        o
    }
    /// a * x + b * y, rounded to 12 fewer bits.
    #[inline(always)]
    fn mix(self, x: i32, b: Self, y: i32) -> Self {
        self.zip(b, |a, b| {
            a.wrapping_mul(x)
                .wrapping_add(b.wrapping_mul(y))
                .wrapping_add(2048)
                >> 12
        })
    }
}
type Lanes = [V; 64];
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Dct,
    Adst,
    Flip,
    Identity,
}
use Kind::*;
/// Column and row transforms of each type.
#[rustfmt::skip]
const KINDS: [(Kind, Kind); 16] = [
    (Dct, Dct), (Adst, Dct), (Dct, Adst), (Adst, Adst), (Flip, Dct), (Dct, Flip),
    (Flip, Flip), (Adst, Flip), (Flip, Adst), (Identity, Identity), (Dct, Identity),
    (Identity, Dct), (Adst, Identity), (Identity, Adst), (Flip, Identity), (Identity, Flip),
];
const ROW_SHIFT: [u32; 19] = [0, 1, 2, 2, 2, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2];
#[rustfmt::skip]
const COS: [i32; 65] = [
    4096, 4095, 4091, 4085, 4076, 4065, 4052, 4036, 4017, 3996, 3973, 3948, 3920, 3889, 3857, 3822,
    3784, 3745, 3703, 3659, 3612, 3564, 3513, 3461, 3406, 3349, 3290, 3229, 3166, 3102, 3035, 2967,
    2896, 2824, 2751, 2675, 2598, 2520, 2440, 2359, 2276, 2191, 2106, 2019, 1931, 1842, 1751, 1660,
    1567, 1474, 1380, 1285, 1189, 1092, 995, 897, 799, 700, 601, 501, 401, 301, 201, 101, 0,
];
const fn cos(angle: usize) -> i32 {
    match angle & 255 {
        a @ 0..=64 => COS[a],
        a @ 65..=128 => -COS[128 - a],
        a @ 129..=192 => -COS[a - 128],
        a => COS[256 - a],
    }
}
#[inline(always)]
fn brev(bits: u32, x: usize) -> usize {
    x.reverse_bits() >> (usize::BITS - bits)
}
/// Rotate two values, exchanging them when `FLIP` is set.
#[inline(always)]
fn rotate<const FLIP: bool>(t: &mut Lanes, a: usize, b: usize, angle: usize) {
    let (c, s) = (cos(angle), cos(angle.wrapping_sub(64)));
    let (x, y) = (t[a], t[b]);
    let (p, q) = (x.mix(c, y, -s), x.mix(s, y, c));
    (t[a], t[b]) = if FLIP { (q, p) } else { (p, q) };
}
/// Sum and difference, limited to a range.
#[inline(always)]
fn butterfly(t: &mut Lanes, a: usize, b: usize, max: i32) {
    let (x, y) = (t[a], t[b]);
    t[a] = x.zip(y, |a, b| a.wrapping_add(b).clamp(-max - 1, max));
    t[b] = x.zip(y, |a, b| a.wrapping_sub(b).clamp(-max - 1, max));
}
/// Butterflies of a stage: groups of `n` values joined from the outside in,
/// every second group upside down.
#[inline(always)]
fn stage(t: &mut Lanes, from: usize, groups: usize, n: usize, max: i32) {
    for g in 0..groups {
        let at = from + g * n;
        for j in 0..n / 2 {
            let (a, b) = (at + j, at + n - 1 - j);
            if g & 1 == 0 {
                butterfly(t, a, b, max);
            } else {
                butterfly(t, b, a, max);
            }
        }
    }
}
/// Numbered steps are those of section 7.13.2.3.
#[inline(always)]
fn dct<const N: u32>(t: &mut Lanes, max: i32) {
    dct_split::<N>(t, max);
    dct_butterflies::<N>(t, max);
    dct_merge::<N>(t, max);
}
#[inline(always)]
fn dct_split<const N: u32>(t: &mut Lanes, max: i32) {
    let old = *t;
    for i in 0..1 << N {
        t[i] = old[brev(N, i)];
    }
    if N == 6 {
        for i in 0..16 {
            rotate::<false>(t, 32 + i, 63 - i, 63 - 4 * brev(4, i));
        }
    }
    if N >= 5 {
        for i in 0..8 {
            rotate::<false>(t, 16 + i, 31 - i, 6 + (brev(3, 7 - i) << 3));
        }
    }
    if N == 6 {
        stage(t, 32, 16, 2, max);
    }
    if N >= 4 {
        for i in 0..4 {
            rotate::<false>(t, 8 + i, 15 - i, 12 + (brev(2, 3 - i) << 4));
        }
    }
    if N >= 5 {
        stage(t, 16, 8, 2, max);
    }
    if N == 6 {
        for i in 0..4 {
            for j in 0..2 {
                let angle = 60 - 16 * brev(2, i) + 64 * j;
                rotate::<true>(t, 62 - i * 4 - j, 33 + i * 4 + j, angle);
            }
        }
    }
}
#[inline(always)]
fn dct_butterflies<const N: u32>(t: &mut Lanes, max: i32) {
    if N >= 3 {
        for i in 0..2 {
            rotate::<false>(t, 4 + i, 7 - i, 56 - 32 * i);
        }
    }
    if N >= 4 {
        stage(t, 8, 4, 2, max);
    }
    if N >= 5 {
        for i in 0..2 {
            for j in 0..2 {
                let angle = 24 + (j << 6) + ((1 - i) << 5);
                rotate::<true>(t, 30 - 4 * i - j, 17 + 4 * i + j, angle);
            }
        }
    }
    if N == 6 {
        stage(t, 32, 8, 4, max);
    }
    rotate::<true>(t, 0, 1, 32);
    rotate::<false>(t, 2, 3, 48);
    if N >= 3 {
        stage(t, 4, 2, 2, max);
    }
    if N >= 4 {
        for i in 0..2 {
            rotate::<true>(t, 14 - i, 9 + i, 48 + 64 * i);
        }
    }
    if N >= 5 {
        stage(t, 16, 4, 4, max);
    }
    if N == 6 {
        for i in 0..2 {
            for j in 0..4 {
                let angle = 56 - i * 32 + (j >> 1) * 64;
                rotate::<true>(t, 61 - i * 8 - j, 34 + i * 8 + j, angle);
            }
        }
    }
}
#[inline(always)]
fn dct_merge<const N: u32>(t: &mut Lanes, max: i32) {
    stage(t, 0, 1, 4, max);
    if N >= 3 {
        rotate::<true>(t, 6, 5, 32);
    }
    if N >= 4 {
        stage(t, 8, 2, 4, max);
    }
    if N >= 5 {
        for i in 0..4 {
            rotate::<true>(t, 29 - i, 18 + i, 48 + (i >> 1) * 64);
        }
    }
    if N == 6 {
        stage(t, 32, 4, 8, max);
    }
    if N >= 3 {
        stage(t, 0, 1, 8, max);
    }
    if N >= 4 {
        for i in 0..2 {
            rotate::<true>(t, 13 - i, 10 + i, 32);
        }
    }
    if N >= 5 {
        stage(t, 16, 2, 8, max);
    }
    if N == 6 {
        for i in 0..8 {
            rotate::<true>(t, 59 - i, 36 + i, if i < 4 { 48 } else { 112 });
        }
    }
    if N >= 4 {
        stage(t, 0, 1, 16, max);
    }
    if N >= 5 {
        for i in 0..4 {
            rotate::<true>(t, 27 - i, 20 + i, 32);
        }
    }
    if N == 6 {
        stage(t, 32, 2, 16, max);
    }
    if N >= 5 {
        stage(t, 0, 1, 32, max);
    }
    if N == 6 {
        for i in 0..8 {
            rotate::<true>(t, 55 - i, 40 + i, 32);
        }
        stage(t, 0, 1, 64, max);
    }
}
#[inline(always)]
fn adst4(t: &mut Lanes) {
    for lane in 0..8 {
        let v: [i32; 4] = std::array::from_fn(|i| t[i].0[lane]);
        let m = |a: i32, b: i32| a.wrapping_mul(b);
        let s0 = m(1321, v[0])
            .wrapping_add(m(3803, v[2]))
            .wrapping_add(m(2482, v[3]));
        let s1 = m(2482, v[0])
            .wrapping_sub(m(1321, v[2]))
            .wrapping_sub(m(3803, v[3]));
        let s2 = m(3344, v[0].wrapping_sub(v[2]).wrapping_add(v[3]));
        let s3 = m(3344, v[1]);
        let out = [
            s0.wrapping_add(s3),
            s1.wrapping_add(s3),
            s2,
            s0.wrapping_add(s1).wrapping_sub(s3),
        ];
        for (i, v) in out.into_iter().enumerate() {
            t[i].0[lane] = v.wrapping_add(2048) >> 12;
        }
    }
}
/// Transforms of 8 (N = 3) and 16 values.
#[inline(always)]
fn adst<const N: u32>(t: &mut Lanes, max: i32) {
    let n = 1 << N;
    let old = *t;
    for i in 0..n {
        t[i] = old[if i & 1 == 1 { i - 1 } else { n - i - 1 }];
    }
    let join = |t: &mut Lanes, groups: usize, half: usize| {
        for g in 0..groups {
            for i in 0..half {
                let a = g * half * 2 + i;
                butterfly(t, a, a + half, max);
            }
        }
    };
    if N == 3 {
        for i in 0..4 {
            rotate::<true>(t, 2 * i, 2 * i + 1, 60 - 16 * i);
        }
    } else {
        for i in 0..8 {
            rotate::<true>(t, 2 * i, 2 * i + 1, 62 - 8 * i);
        }
        join(t, 1, 8);
        for i in 0..2 {
            rotate::<true>(t, 8 + 2 * i, 9 + 2 * i, 56 - 32 * i);
            rotate::<true>(t, 13 + 2 * i, 12 + 2 * i, 8 + 32 * i);
        }
    }
    join(t, n / 8, 4);
    for g in 0..n / 8 {
        for i in 0..2 {
            rotate::<true>(t, 4 + 8 * g + 3 * i, 5 + 8 * g + i, 48 - 32 * i);
        }
    }
    join(t, n / 4, 2);
    for i in 0..n / 4 {
        rotate::<true>(t, 2 + 4 * i, 3 + 4 * i, 32);
    }
    let old = *t;

    for (i, slot) in t[..n].iter_mut().enumerate() {
        let g = i ^ (i >> 1);
        let v = old[brev(N, g & (n - 1))];
        *slot = if i & 1 == 1 {
            v.map(i32::wrapping_neg)
        } else {
            v
        };
    }
}
#[inline(always)]
fn identity(t: &mut Lanes, n: u32) {
    for v in &mut t[..1 << n] {
        // Split so that the products of 20 bit values fit.
        *v = match n {
            2 => v.map(|v| v + ((v * 1697 + 2048) >> 12)),
            3 => v.map(|v| v * 2),
            4 => v.map(|v| v * 2 + ((v * 3394 + 2048) >> 12)),
            _ => v.map(|v| v * 4),
        };
    }
}
vectorized! {
    /// Transform 8 lines of 1 << n values.
    fn pass(t: &mut Lanes, n: u32, kind: Kind, max: i32) {
        match (kind, n) {
            (Dct, 2) => dct::<2>(t, max),
            (Dct, 3) => dct::<3>(t, max),
            (Dct, 4) => dct::<4>(t, max),
            (Dct, 5) => dct::<5>(t, max),
            (Dct, _) => dct::<6>(t, max),
            (Identity, _) => identity(t, n),
            (_, 2) => adst4(t),
            (_, 3) => adst::<3>(t, max),
            _ => adst::<4>(t, max),
        }
    }
    /// Copy 8 columns of coefficients and round them for the row transform.
    fn finish_rows(t: &[V], shift: u32, max: i32, out: &mut [V]) {
        let round = 1 << shift >> 1;
        for (o, v) in out.iter_mut().zip(t) {
            *o = v.map(|v| ((v + round) >> shift).clamp(-max - 1, max));
        }
    }
    fn transpose(rows: &[V], out: &mut [V]) {
        let rows: &[V; 8] = rows[..8].try_into().unwrap();
        let mut t = [V::default(); 8];
        for i in 0..8 {
            for j in 0..8 {
                t[i].0[j] = rows[j].0[i];
            }
        }
        out[..8].copy_from_slice(&t);
    }
    /// Add a transformed column strip `w` wide, upside down if asked.
    fn add(t: &[V], w: usize, flip: bool, out: &mut [u16], stride: usize, max: i32) {
        let h = t.len();
        for (i, line) in out.chunks_mut(stride).take(h).enumerate() {
            let v = &t[if flip { h - 1 - i } else { i }];
            if w == 8 {
                for (o, v) in line[..8].iter_mut().zip(v.0) {
                    *o = (*o as i32 + ((v + 8) >> 4)).clamp(0, max) as u16;
                }
            } else {
                for (o, v) in line[..4].iter_mut().zip(v.0) {
                    *o = (*o as i32 + ((v + 8) >> 4)).clamp(0, max) as u16;
                }
            }
        }
    }
    fn add_constant(out: &mut [u16], stride: usize, w: usize, h: usize, v: i32, max: i32) {
        for line in out.chunks_mut(stride).take(h) {
            for o in &mut line[..w] {
                *o = (*o as i32 + v).clamp(0, max) as u16;
            }
        }
    }
}
fn scale(v: i32) -> i32 {
    (v * 2896 + 2048) >> 12
}

/// Transform and clear a coded unit, adding its residual to the prediction.
pub fn inverse(
    values: &mut [i32; 32 * 32],
    tx: usize,
    unit: Unit,
    out: &mut [u16],
    stride: usize,
    depth: usize,
) {
    let (kind, eob, rows) = (unit.kind, unit.eob, unit.rows as usize);
    let (lw, lh) = (TX_WIDTH_LOG2[tx] as u32, TX_HEIGHT_LOG2[tx] as u32);
    let (w, h) = (1usize << lw, 1usize << lh);
    let row_max = (1 << (depth + 7)) - 1;
    let column_max = (1 << (depth + 5).max(15)) - 1;
    let max = (1 << depth) - 1;
    let rectangular = lw.abs_diff(lh) == 1;
    let shift = ROW_SHIFT[tx];
    if kind == 0 && eob == 1 {
        let mut v = std::mem::take(&mut values[0]);
        if rectangular {
            v = scale(v);
        }
        let v = scale(v).clamp(-row_max - 1, row_max);
        let v = ((v + (1 << shift >> 1)) >> shift).clamp(-column_max - 1, column_max);
        let v = scale(v).clamp(-column_max - 1, column_max);
        add_constant(out, stride, w, h, (v + 8) >> 4, max);
        return;
    }
    let (column, row) = KINDS[kind as usize & 15];
    let coded = w.min(32);
    let mut middle = [[V::default(); 64]; 4];
    for (from, middle) in (0..rows).step_by(8).zip(&mut middle) {
        let mut t = [V::default(); 64];
        let lines = values[from * coded..]
            .chunks_mut(coded)
            .take(8.min(rows - from));
        for (lane, line) in lines.enumerate() {
            for (t, v) in t.iter_mut().zip(line) {
                t.0[lane] = std::mem::take(v);
            }
        }
        if rectangular {
            for v in &mut t[..coded] {
                *v = v.map(scale);
            }
        }
        pass(&mut t, lw, row, row_max);
        finish_rows(&t[..w], shift, column_max, middle);
        if row == Flip {
            middle[..w].reverse();
        }
    }
    for x in (0..w).step_by(8) {
        let mut t = [V::default(); 64];
        for (from, middle) in (0..rows).step_by(8).zip(&middle) {
            transpose(&middle[x..], &mut t[from..]);
        }
        pass(&mut t, lh, column, column_max);
        add(
            &t[..h],
            w.min(8),
            column == Flip,
            &mut out[x..],
            stride,
            max,
        );
    }
}
/// Lossless transform of a 4x4 block.
pub fn walsh(values: &mut [i32; 32 * 32], out: &mut [u16], stride: usize, depth: usize) {
    let step = |v: [i32; 4], shift: u32| {
        let [mut a, mut c, mut d, mut b] = v.map(|v| v >> shift);
        a += c;
        d -= b;
        let e = (a - d) >> 1;
        b = e - b;
        c = e - c;
        a -= b;
        d += c;
        [a, b, c, d]
    };
    let limit = (1 << (depth + 5).max(15)) - 1;
    let mut t = [[0; 4]; 4];
    for (row, v) in t.iter_mut().zip(values.as_chunks_mut::<4>().0.iter_mut()) {
        *row = step([v[0], v[1], v[2], v[3]], 2).map(|v| v.clamp(-limit - 1, limit));
        v.fill(0);
    }
    for x in 0..4 {
        let column = step(std::array::from_fn(|y| t[y][x]), 0);
        for (y, v) in column.into_iter().enumerate() {
            let o = &mut out[y * stride + x];
            *o = (*o as i32 + v).clamp(0, (1 << depth) - 1) as u16;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn constant_blocks_match_the_general_transform() {
        for tx in 0..19 {
            for dc in [-32768, -500, 3, 77, 1000, 32767] {
                let mut one = vec![100u16; 64 * 64];
                let mut two = one.clone();
                let mut values = [0; 1024];
                values[0] = dc;

                let unit = Unit {
                    eob: 1,
                    count: 1,
                    kind: 0,
                    rows: 1,
                };
                inverse(&mut values, tx, unit, &mut one, 64, 8);
                values[0] = dc;
                inverse(&mut values, tx, Unit { eob: 2, ..unit }, &mut two, 64, 8);
                assert_eq!(one, two, "size {tx} value {dc}");
                assert!(values.iter().all(|&v| v == 0));
            }
        }
    }

    #[test]
    fn dc_broadcast_preserves_lane_signs_and_inactive_samples() {
        fn check<const N: u32>() {
            let mut t = [V::default(); 64];
            t[0].0 = [4096, -4096, 0, 0, 0, 0, 0, 8192];
            dct::<N>(&mut t, 32767);
            for row in &t[..1 << N] {
                assert_eq!(row.0, [2896, -2896, 0, 0, 0, 0, 0, 5792]);
            }
            assert!(t[1 << N..].iter().all(|row| row.0 == [0; 8]));
        }
        check::<2>();
        check::<3>();
        check::<4>();
        check::<5>();
        check::<6>();
    }
}
