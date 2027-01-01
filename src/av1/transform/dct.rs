//! AV1 inverse DCT rotations and butterflies in specification order.
use super::*;
/// Butterflies of a stage: groups of `n` values joined from the outside in,
/// every second group upside down.
#[inline(always)]
fn stage(t: &mut Lanes, from: usize, (groups, n): (usize, usize), max: i32) {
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
pub(super) fn dct<const N: u32>(t: &mut Lanes, max: i32) {
    dct_split::<N>(t, max);
    dct_rotate::<N>(t, max);
    dct_butterflies::<N>(t, max);
    merge_four::<N>(t, max);
    merge_eight::<N>(t, max);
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
        stage(t, 32, (16, 2), max);
    }
    split_large::<N>(t, max);
}
#[inline(always)]
fn split_large<const N: u32>(t: &mut Lanes, max: i32) {
    if N >= 4 {
        for i in 0..4 {
            rotate::<false>(t, 8 + i, 15 - i, 12 + (brev(2, 3 - i) << 4));
        }
    }
    if N >= 5 {
        stage(t, 16, (8, 2), max);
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
fn dct_rotate<const N: u32>(t: &mut Lanes, max: i32) {
    if N >= 3 {
        for i in 0..2 {
            rotate::<false>(t, 4 + i, 7 - i, 56 - 32 * i);
        }
    }
    if N >= 4 {
        stage(t, 8, (4, 2), max);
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
        stage(t, 32, (8, 4), max);
    }
}
#[inline(always)]
fn dct_butterflies<const N: u32>(t: &mut Lanes, max: i32) {
    rotate::<true>(t, 0, 1, 32);
    rotate::<false>(t, 2, 3, 48);
    if N >= 3 {
        stage(t, 4, (2, 2), max);
    }
    if N >= 4 {
        for i in 0..2 {
            rotate::<true>(t, 14 - i, 9 + i, 48 + 64 * i);
        }
    }
    if N >= 5 {
        stage(t, 16, (4, 4), max);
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
fn merge_four<const N: u32>(t: &mut Lanes, max: i32) {
    stage(t, 0, (1, 4), max);
    if N >= 3 {
        rotate::<true>(t, 6, 5, 32);
    }
    if N >= 4 {
        stage(t, 8, (2, 4), max);
    }
    if N >= 5 {
        for i in 0..4 {
            rotate::<true>(t, 29 - i, 18 + i, 48 + (i >> 1) * 64);
        }
    }
    if N == 6 {
        stage(t, 32, (4, 8), max);
    }
}
#[inline(always)]
fn merge_eight<const N: u32>(t: &mut Lanes, max: i32) {
    if N >= 3 {
        stage(t, 0, (1, 8), max);
    }
    if N >= 4 {
        for i in 0..2 {
            rotate::<true>(t, 13 - i, 10 + i, 32);
        }
    }
    if N >= 5 {
        stage(t, 16, (2, 8), max);
    }
    if N == 6 {
        for i in 0..8 {
            rotate::<true>(t, 59 - i, 36 + i, if i < 4 { 48 } else { 112 });
        }
    }
}
#[inline(always)]
fn dct_merge<const N: u32>(t: &mut Lanes, max: i32) {
    if N >= 4 {
        stage(t, 0, (1, 16), max);
    }
    if N >= 5 {
        for i in 0..4 {
            rotate::<true>(t, 27 - i, 20 + i, 32);
        }
    }
    if N == 6 {
        stage(t, 32, (2, 16), max);
    }
    if N >= 5 {
        stage(t, 0, (1, 32), max);
    }
    if N == 6 {
        for i in 0..8 {
            rotate::<true>(t, 55 - i, 40 + i, 32);
        }
        stage(t, 0, (1, 64), max);
    }
}
