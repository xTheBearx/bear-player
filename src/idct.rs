// Integer inverse 8 x 8 DCT shared by MPEG video and JPEG: 14-bit cosines,
// rows first with three extra bits, then columns. Well within IEEE 1180.
const W: [i32; 8] = [0, 22725, 21407, 19266, 16383, 12873, 8867, 4520];
#[inline(always)]
fn pass(x: [i32; 8], base: i32, shift: u32) -> [i32; 8] {
    let [_, w1, w2, w3, w4, w5, w6, w7] = W;
    // Damaged coefficients may overflow, which only has to be harmless.
    let m = |a: i32, b: i32| a.wrapping_mul(b);
    let add = |a: i32, b: i32| a.wrapping_add(b);
    let sub = |a: i32, b: i32| a.wrapping_sub(b);
    let (p, q) = (add(base, m(w4, x[4])), sub(base, m(w4, x[4])));
    let r = add(m(w2, x[2]), m(w6, x[6]));
    let s = sub(m(w6, x[2]), m(w2, x[6]));
    let even = [add(p, r), add(q, s), sub(q, s), sub(p, r)];
    let sum = |a, b, c, d| add(add(m(a, x[1]), m(b, x[3])), add(m(c, x[5]), m(d, x[7])));
    let odd = [
        sum(w1, w3, w5, w7),
        sum(w3, -w7, -w1, -w5),
        sum(w5, -w1, w7, w3),
        sum(w7, -w5, w3, -w1),
    ];
    let mut y = [0; 8];
    for i in 0..4 {
        y[i] = add(even[i], odd[i]) >> shift;
        y[7 - i] = sub(even[i], odd[i]) >> shift;
    }
    y
}
/// Coefficients in natural order become samples.
pub(super) fn inverse(c: &mut [i32; 64]) {
    both::<11, 20>(c)
}
/// For samples of twelve bits, which need more headroom.
pub(super) fn inverse_wide(c: &mut [i32; 64]) {
    both::<13, 18>(c)
}
/// The value of all samples without any other coefficient.
pub(super) fn flat(dc: i32) -> i32 {
    W[4].wrapping_mul(dc.wrapping_mul(8).wrapping_add(32)) >> 20
}
fn both<const ROW: u32, const COLUMN: u32>(c: &mut [i32; 64]) {
    for row in c.as_chunks_mut::<8>().0 {
        line::<ROW>(row)
    }
    for k in 0..8 {
        let x: [i32; 8] = std::array::from_fn(|i| c[i * 8 + k]);
        for (i, v) in column::<COLUMN>(x).into_iter().enumerate() {
            c[i * 8 + k] = v
        }
    }
}
/// The first pass, over one row.
pub(super) fn line<const ROW: u32>(row: &mut [i32; 8]) {
    if row[1..].iter().all(|&v| v == 0) {
        *row = [row[0].wrapping_mul(1 << (14 - ROW)); 8];
    } else {
        let base = W[4].wrapping_mul(row[0]).wrapping_add(1 << (ROW - 1));
        *row = pass(*row, base, ROW)
    }
}
/// The second pass, over one column.
pub(super) fn column<const COLUMN: u32>(x: [i32; 8]) -> [i32; 8] {
    let round = 1 << (COLUMN - 15);
    pass(x, W[4].wrapping_mul(x[0].wrapping_add(round)), COLUMN)
}
#[test]
fn accuracy() {
    use std::f64::consts::PI;
    let mut seed = 1u32;
    let mut worst = 0f64;
    for _ in 0..200 {
        let mut c = [0i32; 64];
        for v in c.iter_mut().take(20) {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *v = (seed >> 23) as i32 - 256
        }
        let input = c;
        inverse(&mut c);
        for (i, &v) in c.iter().enumerate() {
            let exact: f64 = (0..64)
                .map(|k| {
                    let f = |x: usize, u: usize| {
                        let n = if u == 0 { 0.5f64.sqrt() } else { 1. };
                        0.5 * n * ((2 * x + 1) as f64 * u as f64 * PI / 16.).cos()
                    };
                    input[k] as f64 * f(i % 8, k % 8) * f(i / 8, k / 8)
                })
                .sum();
            worst = worst.max((v as f64 - exact).abs());
        }
    }
    assert!(worst < 0.7, "{worst}");
}
