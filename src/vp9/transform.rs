//! Inverse transforms (section 8.7).
use crate::simd::vectorized;

/// Numbers wide enough for the products of a bit depth.
trait Word: Copy + Default {
    /// a * x + b * y
    fn mix(self, x: i32, b: Self, y: i32) -> Self;
    fn plus(self, b: Self) -> Self;
    fn minus(self, b: Self) -> Self;
    /// Divide by 1 << shift with rounding.
    fn round(self, shift: u32) -> Self;
    fn from(v: i32) -> Self;
    fn get(self) -> i32;
}
macro_rules! word {
    ($t:ty) => {
        impl Word for $t {
            #[inline(always)]
            fn mix(self, x: i32, b: Self, y: i32) -> Self {
                self.wrapping_mul(x as $t)
                    .wrapping_add(b.wrapping_mul(y as $t))
            }
            #[inline(always)]
            fn plus(self, b: Self) -> Self {
                self.wrapping_add(b)
            }
            #[inline(always)]
            fn minus(self, b: Self) -> Self {
                self.wrapping_sub(b)
            }
            #[inline(always)]
            fn round(self, shift: u32) -> Self {
                self.wrapping_add(1 << shift >> 1) >> shift
            }
            #[inline(always)]
            fn from(v: i32) -> Self {
                v as $t
            }
            #[inline(always)]
            fn get(self) -> i32 {
                self as i32
            }
        }
    };
}
word!(i32);
word!(i64);
// The larger functions below are inlined for the processor's vectors. Without
// optimization that would put the values of all sizes on the stack at once.

/// Eight independent transforms side by side.
#[derive(Clone, Copy, Default)]
#[repr(align(32))]
struct V<T>([T; 8]);
impl<T: Word> V<T> {
    #[inline(always)]
    fn zip(self, b: Self, f: impl Fn(T, T) -> T) -> Self {
        let mut o = self;
        for (v, b) in o.0.iter_mut().zip(b.0) {
            *v = f(*v, b);
        }
        o
    }
    #[inline(always)]
    fn map(self, f: impl Fn(T) -> T) -> Self {
        self.zip(self, |v, _| f(v))
    }
}
/// Values of the transforms by position.
type Lanes<T> = [V<T>];
#[rustfmt::skip]
const COS: [i32; 33] = [
    16384, 16364, 16305, 16207, 16069, 15893, 15679, 15426, 15137, 14811, 14449, 14053, 13623,
    13160, 12665, 12140, 11585, 11003, 10394, 9760, 9102, 8423, 7723, 7005, 6270, 5520, 4756,
    3981, 3196, 2404, 1606, 804, 0,
];
const fn cos(angle: usize) -> i32 {
    match angle & 127 {
        a @ 0..=32 => COS[a],
        a @ 33..=64 => -COS[64 - a],
        a @ 65..=96 => -COS[a - 64],
        a => COS[128 - a],
    }
}
#[inline(always)]
fn brev(bits: u32, x: usize) -> usize {
    x.reverse_bits() >> (usize::BITS - bits)
}
/// Rotate two values without rounding, exchanged when `FLIP` is set.
#[inline(always)]
fn turn<T: Word, const FLIP: bool>(x: V<T>, y: V<T>, angle: usize) -> (V<T>, V<T>) {
    let (c, s) = (cos(angle), cos(angle.wrapping_sub(32)));
    let (p, q) = (
        x.zip(y, |a, b| a.mix(c, b, -s)),
        x.zip(y, |a, b| a.mix(s, b, c)),
    );
    if FLIP { (q, p) } else { (p, q) }
}
#[inline(always)]
fn rotate<T: Word, const FLIP: bool>(t: &mut Lanes<T>, a: usize, b: usize, angle: usize) {
    let (x, y) = turn::<T, FLIP>(t[a], t[b], angle);
    t[a] = x.map(|v| v.round(14));
    t[b] = y.map(|v| v.round(14));
}
#[inline(always)]
fn butterfly<T: Word>(t: &mut Lanes<T>, a: usize, b: usize) {
    let (x, y) = (t[a], t[b]);
    t[a] = x.zip(y, T::plus);
    t[b] = x.zip(y, T::minus);
}
#[inline(always)]
fn butterfly_if<T: Word>(t: &mut Lanes<T>, a: usize, b: usize, flip: bool) {
    if flip {
        butterfly(t, b, a);
    } else {
        butterfly(t, a, b);
    }
}
/// The part of a cosine transform of 1 << N values that follows the one of
/// half the size.
#[cfg_attr(not(debug_assertions), inline(always))]
fn dct_step<T: Word, const N: usize>(t: &mut Lanes<T>) {
    let (n0, n1, n2, n3) = (1 << N, 1 << (N - 1), 1 << (N - 2), 1 << N >> 3);
    if N == 2 {
        rotate::<T, true>(t, 0, 1, 16);
    }
    for i in 0..n2 {
        rotate::<T, false>(t, n1 + i, n0 - 1 - i, 32 - brev(5, n1 + i));
    }
    if N >= 3 {
        for i in 0..n3 {
            for j in 0..2 {
                let a = n1 + 4 * i + 2 * j;
                butterfly_if(t, a, a + 1, j == 1);
            }
        }
    }
    if N == 5 {
        for i in 0..2 {
            for j in 0..2 {
                let (a, b) = (n0 - N + 3 - n2 * j - 4 * i, n1 + N - 4 + n2 * j + 4 * i);
                rotate::<T, true>(t, a, b, 28 - 16 * i + 56 * j);
            }
        }
        for i in 0..2 {
            for j in 0..4 {
                let (a, b) = (n1 + n3 * j + i, n1 + n2 - 5 + n3 * j - i);
                butterfly_if(t, a, b, j & 1 == 1);
            }
        }
    }
    if N >= 4 {
        for i in 0..N - 3 {
            for j in 0..2 {
                let (a, b) = (n0 - N + 2 - i - n2 * j, n1 + N - 3 + i + n2 * j);
                rotate::<T, true>(t, a, b, 24 + 48 * j);
            }
        }
        for i in 0..2 * N - 6 {
            for j in 0..2 {
                let (a, b) = (n1 + n2 * j + i, n1 + n2 - 1 + n2 * j - i);
                butterfly_if(t, a, b, j == 1);
            }
        }
    }
    if N >= 3 {
        for i in 0..n3 {
            rotate::<T, true>(t, n0 - n3 - 1 - i, n1 + n3 + i, 16);
        }
    }
    for i in 0..n1 {
        butterfly(t, i, n0 - 1 - i);
    }
}
#[cfg_attr(not(debug_assertions), inline(always))]
fn dct<T: Word, const N: u32>(t: &mut Lanes<T>) {
    let t = &mut t[..1 << N];
    for i in 0..1 << N {
        let j = brev(N, i);
        if i < j {
            t.swap(i, j);
        }
    }
    dct_step::<T, 2>(t);
    if N >= 3 {
        dct_step::<T, 3>(t);
    }
    if N >= 4 {
        dct_step::<T, 4>(t);
    }
    if N >= 5 {
        dct_step::<T, 5>(t);
    }
}
#[cfg_attr(not(debug_assertions), inline(always))]
fn adst4<T: Word>(t: &mut Lanes<T>) {
    let [a, b, c, d] = [t[0], t[1], t[2], t[3]];
    let zero = V::default();
    let x0 = a.zip(c, |a, c| a.mix(5283, c, 15212));
    let x0 = x0.zip(d.zip(zero, |d, z| d.mix(9929, z, 0)), T::plus);
    let x1 = a.zip(c, |a, c| a.mix(9929, c, -5283));
    let x1 = x1.zip(d.zip(zero, |d, z| d.mix(-15212, z, 0)), T::plus);
    let x2 = a.zip(c, T::minus).zip(d, T::plus);
    let x2 = x2.zip(zero, |v, z| v.mix(13377, z, 0));
    let x3 = b.zip(zero, |v, z| v.mix(13377, z, 0));
    t[0] = x0.zip(x3, |a, b| a.plus(b).round(14));
    t[1] = x1.zip(x3, |a, b| a.plus(b).round(14));
    t[2] = x2.map(|v| v.round(14));
    t[3] = x0.zip(x1, T::plus).zip(x3, |a, b| a.minus(b).round(14));
}
/// Rotate two pairs, then add and subtract them before rounding.
#[cfg_attr(not(debug_assertions), inline(always))]
fn join<T: Word>(
    t: &mut Lanes<T>,
    [a, b]: [usize; 2],
    angle: usize,
    [c, d]: [usize; 2],
    other: usize,
) {
    let mut s = [V::default(); 4];
    (s[0], s[1]) = turn::<T, true>(t[a], t[b], angle);
    (s[2], s[3]) = turn::<T, true>(t[c], t[d], other);
    // The first pair is written in order of position, and so is the second.
    let (one, two) = ([a.min(b), a.max(b)], [c.min(d), c.max(d)]);
    let first = if a < b { [s[0], s[1]] } else { [s[1], s[0]] };
    let second = if c < d { [s[2], s[3]] } else { [s[3], s[2]] };
    for i in 0..2 {
        t[one[i]] = first[i].zip(second[i], |a, b| a.plus(b).round(14));
        t[two[i]] = first[i].zip(second[i], |a, b| a.minus(b).round(14));
    }
}
/// Transforms of 8 (N = 3) and 16 values.
#[cfg_attr(not(debug_assertions), inline(always))]
fn adst<T: Word, const N: u32>(t: &mut Lanes<T>) {
    let n = 1usize << N;
    let t = &mut t[..n];
    let mut old = [V::default(); 16];
    old[..n].copy_from_slice(t);
    for i in 0..n / 2 {
        t[2 * i] = old[n - 1 - 2 * i];
        t[2 * i + 1] = old[2 * i];
    }
    if N == 3 {
        for i in 0..2 {
            let (a, b) = (2 * i, 4 + 2 * i);
            join(t, [a, a + 1], 30 - 8 * i, [b, b + 1], 14 - 8 * i);
        }
        join(t, [4, 5], 24, [7, 6], 8);
        for i in 0..2 {
            butterfly(t, i, 2 + i);
        }
        for i in 0..2 {
            rotate::<T, true>(t, 2 + 4 * i, 3 + 4 * i, 16);
        }
    } else {
        for i in 0..4 {
            let (a, b) = (2 * i, 8 + 2 * i);
            join(t, [a, a + 1], 31 - 4 * i, [b, b + 1], 15 - 4 * i);
        }
        for i in 0..2 {
            let (a, b) = (8 + 2 * i, 12 + 2 * i);
            // Angles of the second pair are negative.
            join(
                t,
                [a, a + 1],
                28 - 16 * i,
                [b, b + 1],
                (128 + 28 - 16 * (i + 2)) & 127,
            );
        }
        for i in 0..4 {
            butterfly(t, i, 4 + i);
        }
        for i in 0..2 {
            let a = 4 + 8 * i;
            join(t, [a, a + 1], 24, [a + 3, a + 2], 8);
        }
        for i in 0..2 {
            for j in 0..2 {
                butterfly(t, 8 * j + i, 2 + 8 * j + i);
            }
        }
        for i in 0..2 {
            for j in 0..2 {
                let a = 2 + 4 * j + 8 * i;
                rotate::<T, false>(t, a, a + 1, 48 + 64 * (i ^ j));
            }
        }
    }
    old[..n].copy_from_slice(t);
    for i in 0..n {
        let v = old[brev(N, i ^ (i >> 1))];
        let negative = if N == 3 {
            i & 1 == 1
        } else {
            matches!(i, 1 | 3 | 13 | 15)
        };
        t[i] = if negative {
            V::default().zip(v, T::minus)
        } else {
            v
        };
    }
}
/// Transform lines of `1 << log` values. (A closure would be compiled without
/// the wider instructions of the function around it.)
#[cfg_attr(not(debug_assertions), inline(always))]
fn line<T: Word>(t: &mut Lanes<T>, log: u32, sine: bool) {
    match (log, sine) {
        (2, false) => dct::<T, 2>(t),
        (3, false) => dct::<T, 3>(t),
        (4, false) => dct::<T, 4>(t),
        (_, false) => dct::<T, 5>(t),
        (2, _) => adst4(t),
        (3, _) => adst::<T, 3>(t),
        _ => adst::<T, 4>(t),
    }
}
/// The whole transform of a block of N values squared.
#[cfg_attr(not(debug_assertions), inline(always))]
fn square<T: Word, const N: usize>(
    values: &mut [i32; 1024],
    kind: usize,
    rows: usize,
    out: &mut [u16],
    stride: usize,
    depth: usize,
) {
    let (n, log) = (N, N.ilog2());
    let mut middle = [[V::<T>::default(); N]; 4];
    for (from, middle) in (0..rows).step_by(8).zip(&mut middle) {
        let lines = values[from * n..]
            .chunks_exact_mut(n)
            .take(8.min(rows - from));
        for (lane, v) in lines.enumerate() {
            for (t, v) in middle.iter_mut().zip(v) {
                t.0[lane] = T::from(std::mem::take(v));
            }
        }
        line(&mut middle[..], log, kind & 2 != 0);
    }
    let shift = (log + 2).min(6);
    let max = (1 << depth) - 1;
    for x in (0..n).step_by(8) {
        let mut t = [V::<T>::default(); N];
        for (from, middle) in (0..rows).step_by(8).zip(&middle) {
            for i in 0..n.min(8) {
                for j in 0..n.min(8) {
                    t[from + i].0[j] = middle[x + j].0[i];
                }
            }
        }
        line(&mut t, log, kind & 1 != 0);
        let w = n.min(8);
        for (o, v) in out[x..].chunks_mut(stride).zip(&t[..n]) {
            let mut sum = [0; 8];
            for (s, v) in sum.iter_mut().zip(v.0) {
                *s = v.round(shift).get();
            }
            for (o, v) in o[..w].iter_mut().zip(sum) {
                *o = (*o as i32).wrapping_add(v).clamp(0, max) as u16;
            }
        }
    }
}
vectorized! {
    fn narrow(
        values: &mut [i32; 1024], log: u32, kind: usize, rows: usize, out: &mut [u16],
        stride: usize,
    ) {
        match log {
            2 => square::<i32, 4>(values, kind, rows, out, stride, 8),
            3 => square::<i32, 8>(values, kind, rows, out, stride, 8),
            4 => square::<i32, 16>(values, kind, rows, out, stride, 8),
            _ => square::<i32, 32>(values, kind, rows, out, stride, 8),
        }
    }
    fn wide(
        values: &mut [i32; 1024], log: u32, kind: usize, rows: usize, out: &mut [u16],
        stride: usize, depth: usize,
    ) {
        match log {
            2 => square::<i64, 4>(values, kind, rows, out, stride, depth),
            3 => square::<i64, 8>(values, kind, rows, out, stride, depth),
            4 => square::<i64, 16>(values, kind, rows, out, stride, depth),
            _ => square::<i64, 32>(values, kind, rows, out, stride, depth),
        }
    }
    fn constant(out: &mut [u16], stride: usize, n: usize, v: i32, max: i32) {
        for o in out.chunks_mut(stride).take(n) {
            for o in &mut o[..n] {
                *o = (*o as i32 + v).clamp(0, max) as u16;
            }
        }
    }
}
/// Transform the coefficients of a block, of which `eob` were coded, and add
/// them to the prediction. The coefficients are cleared.
pub fn inverse(
    values: &mut [i32; 1024],
    tx: usize,
    kind: usize,
    eob: usize,
    out: &mut [u16],
    stride: usize,
    depth: usize,
) {
    let log = tx as u32 + 2;
    let n = 1usize << log;
    if eob == 1 && kind == 0 {
        let v = std::mem::take(&mut values[0]) as i64;
        let v = (v * 11585 + (1 << 13)) >> 14;
        let v = (v * 11585 + (1 << 13)) >> 14;
        let shift = (log + 2).min(6);
        let max = (1 << depth) - 1;
        let v = (v + (1 << shift >> 1)) >> shift;
        constant(out, stride, n, v.clamp(-max - 1, max) as i32, max as i32);
        return;
    }
    // Only the first coefficients in coding order are set, which are near
    // the top.
    let used = values[..n * n].iter().rposition(|&v| v != 0);
    let rows = used.map_or(1, |i| i / n + 1);
    if depth == 8 {
        narrow(values, log, kind, rows, out, stride);
    } else {
        wide(values, log, kind, rows, out, stride, depth);
    }
}
/// Lossless transform of a 4x4 block.
pub fn walsh(values: &mut [i32; 1024], out: &mut [u16], stride: usize, depth: usize) {
    let step = |v: [i32; 4], shift: u32| {
        let [mut a, mut c, mut d, mut b] = v.map(|v| v >> shift);
        a = a.wrapping_add(c);
        d = d.wrapping_sub(b);
        let e = a.wrapping_sub(d) >> 1;
        b = e.wrapping_sub(b);
        c = e.wrapping_sub(c);
        [a.wrapping_sub(b), b, c, d.wrapping_add(c)]
    };
    let mut t = [[0; 4]; 4];
    for (row, v) in t.iter_mut().zip(values.as_chunks_mut::<4>().0.iter_mut()) {
        *row = step([v[0], v[1], v[2], v[3]], 2);
        v.fill(0);
    }
    for x in 0..4 {
        let column = step(std::array::from_fn(|y| t[y][x]), 0);
        for (y, v) in column.into_iter().enumerate() {
            let o = &mut out[y * stride + x];
            *o = (*o as i32).wrapping_add(v).clamp(0, (1 << depth) - 1) as u16;
        }
    }
}
