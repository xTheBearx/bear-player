//! Inverse 8 × 8 DCT in the integer precisions common for these formats.
//! Results equal those of FFmpeg, whose arithmetic others compare with.
use crate::simd::vectorized;
/// 64 coefficients, rows and columns exchanged: the line of a value is its
/// horizontal frequency.
pub type Block = [i16; 64];
/// Samples of eight bits.
pub const EIGHT: usize = 0;
/// Samples of ten bits.
pub const TEN: usize = 1;
/// Samples of ten bits from coefficients with two more, centred on zero.
pub const SHIFTED: usize = 2;
/// Samples of twelve bits.
pub const TWELVE: usize = 3;
/// The usual order of coefficients, rows first.
pub const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
struct Scale {
    /// Cosines from the first to the seventh.
    w: [i32; 7],
    row: u32,
    column: u32,
}
const SCALES: [Scale; 4] = {
    let near = [22725, 21407, 19265, 16384, 12873, 8867, 4520];
    [
        Scale {
            w: [22725, 21407, 19266, 16383, 12873, 8867, 4520],
            row: 11,
            column: 20,
        },
        Scale {
            w: near,
            row: 12,
            column: 19,
        },
        Scale {
            w: near,
            row: 15,
            column: 18,
        },
        Scale {
            w: [45451, 42813, 38531, 32767, 25746, 17734, 9041],
            row: 16,
            column: 17,
        },
    ]
};
/// A row with nothing but its first value, where rounding differs from the
/// general rule.
#[inline(always)]
const fn lone(kind: usize, v: i32) -> i32 {
    match kind {
        EIGHT => v << 3,
        TEN => v << 2,
        _ => (v + 1) >> 1,
    }
}
type Lines = [[i32; 8]; 8];

#[inline(always)]
fn parts(x: &Lines, i: usize, base: i32, w: &[i32; 7]) -> ([i32; 4], [i32; 4]) {
    let [w1, w2, w3, w4, w5, w6, w7] = *w;
    // Damaged coefficients may overflow, which only has to be harmless.
    let m = |a: i32, k: usize| a.wrapping_mul(x[k][i]);
    let sum = |a: i32, b: i32, c: i32, d: i32| {
        m(a, 1)
            .wrapping_add(m(b, 3))
            .wrapping_add(m(c, 5))
            .wrapping_add(m(d, 7))
    };
    let (p, q) = (base.wrapping_add(m(w4, 4)), base.wrapping_sub(m(w4, 4)));
    let r = m(w2, 2).wrapping_add(m(w6, 6));
    let s = m(w6, 2).wrapping_sub(m(w2, 6));
    let odd = [
        sum(w1, w3, w5, w7),
        sum(w3, -w7, -w1, -w5),
        sum(w5, -w1, w7, w3),
        sum(w7, -w5, w3, -w1),
    ];
    let even = [
        p.wrapping_add(r),
        q.wrapping_add(s),
        q.wrapping_sub(s),
        p.wrapping_sub(r),
    ];

    (even, odd)
}
/// Eight transforms side by side. `base` holds the first values with their
/// weight and rounding.
#[inline(always)]
fn pass(x: &Lines, base: [i32; 8], w: &[i32; 7], shift: u32) -> Lines {
    let mut y = [[0; 8]; 8];

    for (i, v) in base.into_iter().enumerate() {
        let (even, odd) = parts(x, i, v, w);
        y[0][i] = even[0].wrapping_add(odd[0]) >> shift;
        y[1][i] = even[1].wrapping_add(odd[1]) >> shift;
        y[2][i] = even[2].wrapping_add(odd[2]) >> shift;
        y[3][i] = even[3].wrapping_add(odd[3]) >> shift;
        y[4][i] = even[3].wrapping_sub(odd[3]) >> shift;
        y[5][i] = even[2].wrapping_sub(odd[2]) >> shift;
        y[6][i] = even[1].wrapping_sub(odd[1]) >> shift;
        y[7][i] = even[0].wrapping_sub(odd[0]) >> shift;
    }
    y
}
/// The rows of a block, still with rows and columns exchanged.
#[inline(always)]
fn rows<const KIND: usize>(c: &Block) -> [[i16; 8]; 8] {
    let s = const { &SCALES[KIND] };
    let mut x: Lines = [[0; 8]; 8];
    for (x, c) in x.iter_mut().zip(c.as_chunks::<8>().0) {
        *x = c.map(i32::from)
    }
    let first = x[0];
    let base = first.map(|v| s.w[3].wrapping_mul(v).wrapping_add(1 << (s.row - 1)));
    let y = pass(&x, base, &s.w, s.row);
    let mut some = [0; 8];
    for x in &x[1..] {
        for (s, v) in some.iter_mut().zip(x) {
            *s |= v
        }
    }
    let mut out = [[0; 8]; 8];
    for (o, y) in out.iter_mut().zip(&y) {
        for i in 0..8 {
            let v = if some[i] == 0 {
                lone(KIND, first[i])
            } else {
                y[i]
            };
            // Strong contrasts exceed the range a little.
            o[i] = v.clamp(-32768, 32767) as i16
        }
    }
    out
}
vectorized! {
    /// Transform a block and store its samples within limits. `lift` is added
    /// to the first line between the two passes.
    pub fn store<const KIND: usize>(
        c: &Block,
        lift: i32,
        out: &mut [u16],
        stride: usize,
        low: i32,
        high: i32,
    ) {
        let s = const { &SCALES[KIND] };
        let mut x: Lines = [[0; 8]; 8];
        for (x, r) in x.iter_mut().zip(crate::simd::transpose(rows::<KIND>(c))) {
            *x = r.map(i32::from)
        }
        let round = lift + (1 << (s.column - 1)) / s.w[3];
        let base = x[0].map(|v| s.w[3].wrapping_mul(v.wrapping_add(round)));
        let y = pass(&x, base, &s.w, s.column);
        for (i, y) in y.iter().enumerate() {
            let line: &mut [u16; 8] = (&mut out[i * stride..][..8]).try_into().unwrap();
            for (o, v) in line.iter_mut().zip(y) {
                *o = (*v).max(low).min(high) as u16
            }
        }
    }
}
/// A block without any coefficient but the first.
pub fn flat<const KIND: usize>(
    first: i16,
    lift: i32,
    (out, stride): (&mut [u16], usize),
    (low, high): (i32, i32),
) {
    let s = const { &SCALES[KIND] };
    let v = lone(KIND, first as i32) as i16 as i32 + lift + (1 << (s.column - 1)) / s.w[3];
    let v = (s.w[3].wrapping_mul(v) >> s.column).clamp(low, high) as u16;
    for line in out.chunks_mut(stride).take(8) {
        line[..8].fill(v)
    }
}
/// The transform of blocks which hold two fields: 8 values across, 4 down in
/// the sum and in the difference of the fields. The coefficients of both take
/// alternate lines.
pub fn fields(c: &Block, out: &mut [u16; 64]) {
    // 0.6532814824 and 0.2705980501 with twelve bits.
    const C: [i32; 2] = [2676, 1108];
    let mut x = *c;
    for v in x.as_chunks_mut::<8>().0 {
        for v in v.as_chunks_mut::<2>().0 {
            *v = [v[0].wrapping_add(v[1]), v[0].wrapping_sub(v[1])]
        }
    }
    let x = rows::<EIGHT>(&x);
    for (i, x) in x.iter().enumerate() {
        for field in 0..2 {
            let [a, b, c, d] = [0, 2, 4, 6].map(|k| x[k + field] as i32);
            let (p, q) = (((a + c) << 11) + (1 << 16), ((a - c) << 11) + (1 << 16));
            let (r, s) = (b * C[0] + d * C[1], b * C[1] - d * C[0]);
            for (k, v) in [p + r, q + s, q - s, p - r].into_iter().enumerate() {
                out[(2 * k + field) * 8 + i] = (v >> 17).clamp(0, 255) as u16
            }
        }
    }
}
#[cfg(test)]
// Each precision, and how much its output is scaled down.
fn run<const KIND: usize>(c: &Block) -> [u16; 64] {
    let mut out = [0; 64];
    // Half of the range in front of the second pass.
    let lift = if KIND == TWELVE { 1 << 13 } else { 1 << 12 };
    store::<KIND>(c, lift, &mut out, 8, 0, 1 << 14);
    out
}
#[test]
fn accuracy() {
    let mut seed = 1u32;
    let cosine = |x: usize, u: usize| {
        let n = if u == 0 { 0.5f64.sqrt() } else { 1. };
        0.5 * n * ((2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / 16.).cos()
    };
    for _ in 0..100 {
        let mut c = [0i16; 64];
        for v in c.iter_mut().take(24) {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *v = (seed >> 22) as i16 - 512
        }
        let all = [
            (run::<EIGHT>(&c), 1., 64.),
            (run::<TEN>(&c), 1., 128.),
            (run::<SHIFTED>(&c), 4., 256.),
            (run::<TWELVE>(&c), 1., 2048.),
        ];
        for (n, (out, scale, middle)) in all.into_iter().enumerate() {
            for (i, &v) in out.iter().enumerate() {
                let exact: f64 = (0..64)
                    .map(|k| c[k] as f64 * cosine(i % 8, k / 8) * cosine(i / 8, k % 8))
                    .sum();
                let exact = (exact / scale + middle).max(0.);
                assert!((v as f64 - exact).abs() < 1.6, "{n} {i} {v} {exact}");
            }
        }
    }
}
#[test]
fn single_values_agree() {
    for v in [-1024, -5, -1, 0, 1, 3, 7, 200, 1024, 2047] {
        let mut c = [0; 64];
        c[0] = v;
        let (mut a, mut b) = ([0; 64], [0; 64]);
        store::<EIGHT>(&c, 0, &mut a, 8, 0, 255);
        flat::<EIGHT>(v, 0, (&mut b, 8), (0, 255));
        assert_eq!(a, b);
        store::<SHIFTED>(&c, 8192, &mut a, 8, 4, 1019);
        flat::<SHIFTED>(v, 8192, (&mut b, 8), (4, 1019));
        assert_eq!(a, b);
        store::<TWELVE>(&c, 8192, &mut a, 8, 4, 4091);
        flat::<TWELVE>(v, 8192, (&mut b, 8), (4, 4091));
        assert_eq!(a, b);
    }
}
