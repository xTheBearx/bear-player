//! Asymmetric sine transforms of four, eight and sixteen lanes.
use super::lanes::{Lanes, V, Word, brev, butterfly, rotate, turn};
#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn adst4<T: Word>(t: &mut Lanes<T>) {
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

    ([a, b], angle): ([usize; 2], usize),
    ([c, d], other): ([usize; 2], usize),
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
#[cfg_attr(not(debug_assertions), inline(always))]
fn eight<T: Word>(t: &mut Lanes<T>) {
    for i in 0..2 {
        let (a, b) = (2 * i, 4 + 2 * i);
        join(t, ([a, a + 1], 30 - 8 * i), ([b, b + 1], 14 - 8 * i));
    }
    join(t, ([4, 5], 24), ([7, 6], 8));
    for i in 0..2 {
        butterfly(t, i, 2 + i);
    }
    for i in 0..2 {
        rotate::<T, true>(t, 2 + 4 * i, 3 + 4 * i, 16);
    }
}
#[cfg_attr(not(debug_assertions), inline(always))]
fn sixteen<T: Word>(t: &mut Lanes<T>) {
    for i in 0..4 {
        let (a, b) = (2 * i, 8 + 2 * i);
        join(t, ([a, a + 1], 31 - 4 * i), ([b, b + 1], 15 - 4 * i));
    }
    for i in 0..2 {
        let (a, b) = (8 + 2 * i, 12 + 2 * i);
        // Angles of the second pair are negative.

        join(
            t,
            ([a, a + 1], 28 - 16 * i),
            ([b, b + 1], (128 + 28 - 16 * (i + 2)) & 127),
        );
    }
    for i in 0..4 {
        butterfly(t, i, 4 + i);
    }
    for i in 0..2 {
        let a = 4 + 8 * i;
        join(t, ([a, a + 1], 24), ([a + 3, a + 2], 8));
    }
    finish(t)
}
#[cfg_attr(not(debug_assertions), inline(always))]
fn finish<T: Word>(t: &mut Lanes<T>) {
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
/// Transforms of 8 (N = 3) and 16 values.
#[cfg_attr(not(debug_assertions), inline(always))]
pub(super) fn adst<T: Word, const N: u32>(t: &mut Lanes<T>) {
    let n = 1usize << N;
    let t = &mut t[..n];
    let mut old = [V::default(); 16];
    old[..n].copy_from_slice(t);
    for i in 0..n / 2 {
        t[2 * i] = old[n - 1 - 2 * i];
        t[2 * i + 1] = old[2 * i];
    }
    if N == 3 {
        eight(t)
    } else {
        sixteen(t)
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
