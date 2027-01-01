//! Inverse transforms of the MPEG-4 family. Encoders and decoders drift apart
//! unless they round alike, so there is one for each family of encoders.
use crate::{idct, simd::vectorized};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Transform {
    /// Shared with MPEG-2 and JPEG.
    Common,
    Xvid,
    /// Windows Media Video 8.
    Windows,
}
/// Coefficients in natural order become samples.
pub fn inverse(kind: Transform, c: &mut [i32; 64]) {
    match kind {
        Transform::Common => idct::inverse(c),
        Transform::Xvid => xvid(c),
        Transform::Windows => windows(c),
    }
}

// Cosines of the even and odd half of a row, scaled for each row so that the
// column pass can do with tangents only.
const ROWS: [([i32; 7], i32); 8] = {
    const A: [i32; 7] = [22725, 21407, 19266, 16384, 12873, 8867, 4520];
    const B: [i32; 7] = [31521, 29692, 26722, 22725, 17855, 12299, 6270];
    const C: [i32; 7] = [29692, 27969, 25172, 21407, 16819, 11585, 5906];
    const D: [i32; 7] = [26722, 25172, 22654, 19266, 15137, 10426, 5315];
    [
        (A, 65536),
        (B, 3597),
        (C, 2260),
        (D, 1203),
        (A, 0),
        (D, 120),
        (C, 512),
        (B, 512),
    ]
};
vectorized! {
fn xvid(c: &mut [i32; 64]) {
    for (row, (w, round)) in c.as_chunks_mut::<8>().0.iter_mut().zip(ROWS) {
        let m = |a: usize, b: usize| w[a - 1].wrapping_mul(row[b]);
        let sum = |a: i32, b: i32, c: i32, d: i32| {
            a.wrapping_add(b).wrapping_add(c).wrapping_add(d)
        };
        let k = m(4, 0).wrapping_add(round);
        let even = [
            sum(k, m(2, 2), m(4, 4), m(6, 6)),
            sum(k, m(6, 2), -m(4, 4), -m(2, 6)),
            sum(k, -m(6, 2), -m(4, 4), m(2, 6)),
            sum(k, -m(2, 2), m(4, 4), -m(6, 6)),
        ];
        let odd = [
            sum(m(1, 1), m(3, 3), m(5, 5), m(7, 7)),
            sum(m(3, 1), -m(7, 3), -m(1, 5), -m(5, 7)),
            sum(m(5, 1), -m(1, 3), m(7, 5), m(3, 7)),
            sum(m(7, 1), -m(5, 3), m(3, 5), -m(1, 7)),
        ];
        for i in 0..4 {
            row[i] = (even[i].wrapping_add(odd[i]) >> 11) as i16 as i32;
            row[7 - i] = (even[i].wrapping_sub(odd[i]) >> 11) as i16 as i32;
        }
    }
    // Sixteen bits of precision remain after each multiplication.
    let high = |f: i32, x: i32| f.wrapping_mul(x) >> 16;
    const TAN: [i32; 4] = [0, 0x32ec, 0x6a0a, 0xab0e];
    const ROOT: i32 = 0x5a82;
    let old = *c;
    for i in 0..8 {
        let x = |k: usize| old[8 * k + i];
        let a = high(TAN[1], x(7)) + x(1);
        let b = high(TAN[1], x(1)) - x(7);
        let d = high(TAN[3], x(5)) + x(3);
        let e = high(TAN[3], x(3)) - x(5);
        let (o0, o3) = (a + d, b - e);
        let (p, q) = (a - d, b + e);
        let (o1, o2) = (2 * high(ROOT, p + q), 2 * high(ROOT, p - q));
        let r = high(TAN[2], x(6)) + x(2);
        let s = high(TAN[2], x(2)) - x(6);
        let (t, u) = (x(0) + x(4), x(0) - x(4));
        for (k, (e, o)) in [(t + r, o0), (u + s, o1), (u - s, o2), (t - r, o3)]
            .into_iter()
            .enumerate()
        {
            c[8 * k + i] = (e + o) >> 6;
            c[8 * (7 - k) + i] = (e - o) >> 6;
        }
    }
}
}

fn windows_factors(x: [i32; 8], early: u32) -> [i32; 8] {
    // Cosines times the square root of eight, with eleven bits.
    const W: [i32; 8] = [2048, 2841, 2676, 2408, 2048, 1609, 1108, 565];
    let m = |a: usize, b: usize| W[a].wrapping_mul(x[b]);
    let round = |v: i32| v.wrapping_add((1 << early) >> 1) >> early;
    let even = |a: i32, b: i32| a.wrapping_add(b) >> early;
    let a1 = round(m(1, 1).wrapping_add(m(7, 7)));
    let a7 = round(m(7, 1).wrapping_sub(m(1, 7)));
    let a5 = round(m(5, 5).wrapping_add(m(3, 3)));
    let a3 = round(m(3, 5).wrapping_sub(m(5, 3)));
    let a2 = round(m(2, 2).wrapping_add(m(6, 6)));
    let a6 = round(m(6, 2).wrapping_sub(m(2, 6)));
    let a0 = even(m(0, 0), m(0, 4));
    let a4 = even(m(0, 0), -m(0, 4));

    [a0, a1, a2, a3, a4, a5, a6, a7]
}
fn windows_pass(x: [i32; 8], early: u32, late: u32) -> [i32; 8] {
    let [a0, a1, a2, a3, a4, a5, a6, a7] = windows_factors(x, early);
    let half = |v: i32| v.wrapping_mul(181).wrapping_add(128) >> 8;
    let p = a1.wrapping_sub(a5);
    let q = a7.wrapping_sub(a3);
    let odd = [
        a1.wrapping_add(a5),
        half(p.wrapping_add(q)),
        half(p.wrapping_sub(q)),
        a7.wrapping_add(a3),
    ];
    let even = [
        a0.wrapping_add(a2),
        a4.wrapping_add(a6),
        a4.wrapping_sub(a6),
        a0.wrapping_sub(a2),
    ];
    let mut y = [0; 8];
    for i in 0..4 {
        let base = even[i].wrapping_add(1 << (late - 1));
        y[i] = base.wrapping_add(odd[i]) >> late;
        y[7 - i] = base.wrapping_sub(odd[i]) >> late;
    }
    y.map(|v| v as i16 as i32)
}
fn windows(c: &mut [i32; 64]) {
    for row in c.as_chunks_mut::<8>().0 {
        *row = windows_pass(*row, 0, 8)
    }
    for k in 0..8 {
        let y = windows_pass(std::array::from_fn(|i| c[8 * i + k]), 3, 14);
        for (i, v) in y.into_iter().enumerate() {
            c[8 * i + k] = v
        }
    }
}

/// Four points with a given precision. Half a cosine of 1/16 and 3/16 turn.
fn short(x: [i32; 4], bits: u32, shift: u32) -> [i32; 4] {
    let [a, b, c] = if bits == 12 {
        [3784, 1567, 2896]
    } else {
        [30274, 12540, 23170]
    };
    let round = 1 << (shift - 1);
    let m = |f: i32, v: i32| f.wrapping_mul(v);
    let p = m(c, x[0] + x[2]).wrapping_add(round);
    let q = m(c, x[0] - x[2]).wrapping_add(round);
    let r = m(a, x[1]).wrapping_add(m(b, x[3]));
    let s = m(b, x[1]).wrapping_sub(m(a, x[3]));
    [
        p.wrapping_add(r),
        q.wrapping_add(s),
        q.wrapping_sub(s),
        p.wrapping_sub(r),
    ]
    .map(|v| v >> shift)
}
/// Four rows of eight samples from the upper half of the coefficients.
pub fn wide(c: &mut [i32; 64]) {
    for row in &mut c.as_chunks_mut::<8>().0[..4] {
        idct::line::<11>(row);
    }
    for k in 0..8 {
        let y = short(std::array::from_fn(|i| c[8 * i + k]), 12, 17);
        for (i, v) in y.into_iter().enumerate() {
            c[8 * i + k] = v
        }
    }
}
/// Eight rows of four samples from the left half of the coefficients.
pub fn tall(c: &mut [i32; 64]) {
    for row in c.as_chunks_mut::<8>().0 {
        let y = short([row[0], row[1], row[2], row[3]], 15, 11);
        row[..4].copy_from_slice(&y);
    }
    for k in 0..4 {
        let y = idct::column::<20>(std::array::from_fn(|i| c[8 * i + k]));
        for (i, v) in y.into_iter().enumerate() {
            c[8 * i + k] = v
        }
    }
}

#[test]
fn windows_transform_keeps_negative_dc_sign() {
    let mut c = [0; 64];
    c[0] = -64;
    windows(&mut c);
    assert_eq!(c, [-8; 64]);
}
