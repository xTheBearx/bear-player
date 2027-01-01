// Inverse transforms, H.266 8.7.4. Every pass handles eight columns at a
// time, so the compiler can use one vector for each row.
use super::tables::*;
/// Coefficients or residuals of a block, one row after another.
pub type Block = [i32; 64 * 64];
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    Cosine,
    /// Sine and cosine transforms of types seven and eight.
    Sine,
    Flipped,
}
type Row = [i32; 8];
/// First column of the largest transform; the others are parts of it.
const COSINE: [i32; 64] = [
    64, 91, 90, 90, 90, 90, 90, 90, 89, 88, 88, 87, 87, 86, 85, 84, 83, 83, 82, 81, 80, 79, 78, 77,
    75, 73, 73, 71, 70, 69, 67, 65, 64, 62, 61, 59, 57, 56, 54, 52, 50, 48, 46, 44, 43, 41, 38, 37,
    36, 33, 31, 28, 25, 24, 22, 20, 18, 15, 13, 11, 9, 7, 4, 2,
];
/// Factor of frequency `n` at sample `m` of a transform of `size` samples.
const fn cosine(size: usize, n: usize, m: usize) -> i32 {
    let mut k = 64 / size * n * (2 * m + 1) % 256;
    let mut sign = 1;
    if k > 128 {
        k = 256 - k
    }
    if k > 64 {
        k = 128 - k;
        sign = -1
    }
    if k == 64 { 0 } else { sign * COSINE[k] }
}
/// Odd rows of the transforms of 4 to 64 samples, by half the size.
const fn odd<const N: usize>() -> [[i32; N]; N] {
    let mut t = [[0; N]; N];
    let mut i = 0;
    while i < N * N {
        t[i / N][i % N] = cosine(2 * N, 2 * (i / N) + 1, i % N);
        i += 1
    }
    t
}
static ODD2: [[i32; 2]; 2] = odd();
static ODD4: [[i32; 4]; 4] = odd();
static ODD8: [[i32; 8]; 8] = odd();
static ODD16: [[i32; 16]; 16] = odd();
static ODD32: [[i32; 32]; 32] = odd();
const SINE4: [i32; 4] = [29, 55, 74, 84];
const SINE8: [i32; 8] = [17, 32, 46, 60, 71, 78, 85, 86];
const SINE16: [i32; 16] = [
    8, 17, 25, 33, 40, 48, 55, 62, 68, 73, 77, 81, 85, 87, 88, 88,
];
const SINE32: [i32; 32] = [
    4, 9, 13, 17, 21, 26, 30, 34, 38, 42, 46, 50, 53, 56, 60, 63, 66, 68, 72, 74, 77, 78, 80, 82,
    84, 85, 86, 87, 88, 89, 90, 90,
];
/// All rows of a sine transform from its first row.
const fn sine<const N: usize>(first: [i32; N]) -> [[i32; N]; N] {
    let mut t = [[0; N]; N];
    let period = 2 * N + 1;
    let mut i = 0;
    while i < N * N {
        let mut k = (2 * (i / N) + 1) * (i % N + 1) % (2 * period);
        let mut sign = 1;
        if k > period {
            k = 2 * period - k;
            sign = -1
        }
        if k > N {
            k = period - k
        }
        t[i / N][i % N] = if k == 0 { 0 } else { sign * first[k - 1] };
        i += 1
    }
    t
}
static SINES4: [[i32; 4]; 4] = sine(SINE4);
static SINES8: [[i32; 8]; 8] = sine(SINE8);
static SINES16: [[i32; 16]; 16] = sine(SINE16);
static SINES32: [[i32; 32]; 32] = sine(SINE32);
/// Sum of products of `count` rows with one column of factors.
#[inline(always)]
fn product(rows: &[Row], step: usize, count: usize, factor: impl Fn(usize) -> i32) -> Row {
    let mut sum = [0i32; 8];
    for k in 0..count {
        let f = factor(k);
        for (s, v) in sum.iter_mut().zip(&rows[k * step]) {
            *s = s.wrapping_add(v.wrapping_mul(f))
        }
    }
    sum
}
/// Combine even and odd halves into both ends of the output.
#[inline(always)]
fn join<const N: usize>(even: &[Row], odd: &[Row; N], out: &mut [Row]) {
    for i in 0..N {
        for l in 0..8 {
            let (a, b) = (even[i][l], odd[i][l]);
            out[i][l] = a.wrapping_add(b);
            out[2 * N - 1 - i][l] = a.wrapping_sub(b)
        }
    }
}
/// `rows` are the coefficients `step` apart, of which the first `n` count.
#[inline(always)]
fn half<const N: usize>(
    table: &[[i32; N]; N],
    even: &[Row],
    (rows, step, n): (&[Row], usize, usize),
    out: &mut [Row],
) {
    let mut odd = [[0; 8]; N];
    for (i, v) in odd.iter_mut().enumerate() {
        *v = product(&rows[step.min(rows.len() - 1)..], 2 * step, n / 2, |k| {
            table[k][i]
        })
    }
    join(even, &odd, out)
}
#[inline(always)]
fn even2(rows: &[Row], step: usize, n: usize) -> [Row; 2] {
    let mut out = [[0; 8]; 2];
    for l in 0..8 {
        let a = rows[0][l].wrapping_mul(64);
        let b = if n > 1 {
            rows[step][l].wrapping_mul(64)
        } else {
            0
        };
        out[0][l] = a.wrapping_add(b);
        out[1][l] = a.wrapping_sub(b)
    }
    out
}
/// Inverse cosine transform of `1 << log` rows, of which `n` are not zero.
#[inline(always)]
fn cosines(rows: &[Row], log: usize, n: usize, out: &mut [Row]) {
    // At every level half of the rows are left.
    let left = |level: usize| n.div_ceil(1 << (log - level));
    let step = |level: usize| 1usize << (log - level);
    let two = even2(rows, step(1), left(1));
    if log == 1 {
        out[..2].copy_from_slice(&two);
        return;
    }
    let mut four = [[0; 8]; 4];
    half(&ODD2, &two, (rows, step(2), left(2)), &mut four);
    if log == 2 {
        out[..4].copy_from_slice(&four);
        return;
    }
    let mut eight = [[0; 8]; 8];
    half(&ODD4, &four, (rows, step(3), left(3)), &mut eight);
    if log == 3 {
        out[..8].copy_from_slice(&eight);
        return;
    }

    large_cosines((rows, log, n), &eight, out)
}
#[inline(always)]
fn large_cosines((rows, log, n): (&[Row], usize, usize), eight: &[Row], out: &mut [Row]) {
    let left = |level: usize| n.div_ceil(1 << (log - level));
    let step = |level: usize| 1usize << (log - level);
    let mut most = [[0; 8]; 16];
    half(&ODD8, eight, (rows, step(4), left(4)), &mut most);
    if log == 4 {
        out[..16].copy_from_slice(&most);
        return;
    }
    let mut large = [[0; 8]; 32];
    half(&ODD16, &most, (rows, step(5), left(5)), &mut large);
    if log == 5 {
        out[..32].copy_from_slice(&large);
        return;
    }
    half(&ODD32, &large, (rows, 1, n), out)
}
#[inline(always)]
fn sines<const N: usize>(
    t: &[[i32; N]; N],
    (rows, n): (&[Row], usize),
    flip: bool,
    out: &mut [Row],
) {
    for m in 0..N {
        out[m] = if flip {
            product(rows, 1, n, |k| {
                let v = t[k][N - 1 - m];
                if k % 2 == 0 { v } else { -v }
            })
        } else {
            product(rows, 1, n, |k| t[k][m])
        }
    }
}
#[inline(always)]
fn line(kind: Kind, rows: &[Row], (log, n): (usize, usize), out: &mut [Row]) {
    let flip = kind == Kind::Flipped;
    match (kind, log) {
        (Kind::Cosine, _) => cosines(rows, log, n, out),
        (_, 2) => sines(&SINES4, (rows, n), flip, out),
        (_, 3) => sines(&SINES8, (rows, n), flip, out),
        (_, 4) => sines(&SINES16, (rows, n), flip, out),
        _ => sines(&SINES32, (rows, n), flip, out),
    }
}
wide! {
    /// Replace coefficients by residuals. `n` is the size of the part that
    /// can have nonzero coefficients, `kinds` the transforms of rows and
    /// columns, and `shift` scales the result.
    pub fn inverse(
        b: &mut Block,
        logs: (usize, usize),
        n: (usize, usize),
        kinds: (Kind, Kind),
        shift: i32,
        range: i32,
    ) {
        let (w, h) = (1usize << logs.0, 1usize << logs.1);
        let mut rows = [[0i32; 8]; 64];
        let mut out = [[0i32; 8]; 64];
        let most = (1 << range) - 1;
        if h > 1 {
            for x in (0..n.0).step_by(8) {
                let count = (w - x).min(8);
                for (row, line) in rows[..n.1].iter_mut().zip(b.chunks_exact(w)) {
                    row[..count].copy_from_slice(&line[x..x + count])
                }
                line(kinds.1, &rows, (logs.1, n.1), &mut out);
                for (row, line) in out[..h].iter().zip(b.chunks_exact_mut(w)) {
                    for (d, v) in line[x..x + count].iter_mut().zip(row) {
                        *d = if w > 1 {
                            (v.wrapping_add(64) >> 7).clamp(-most - 1, most)
                        } else {
                            *v
                        }
                    }
                }
            }
        }
        let round = 1i32 << (shift - 1);
        if w > 1 {
            for y in (0..h).step_by(8) {
                let count = (h - y).min(8);
                let part = &mut b[y * w..(y + count) * w];
                for (x, row) in rows[..n.0].iter_mut().enumerate() {
                    for (l, v) in row[..count].iter_mut().enumerate() {
                        *v = part[l * w + x]
                    }
                }
                line(kinds.0, &rows, (logs.0, n.0), &mut out);
                for (l, line) in part.chunks_exact_mut(w).enumerate() {
                    for (d, row) in line.iter_mut().zip(&out) {
                        *d = row[l].wrapping_add(round) >> shift
                    }
                }
            }
        } else {
            for v in &mut b[..h] {
                *v = v.wrapping_add(round) >> shift
            }
        }
    }
}
/// Secondary transform of the first coefficients of a block, H.266 8.7.4.2.
/// `mode` is the prediction mode after the wide angle mapping.
pub fn secondary(b: &mut Block, (lw, lh): (usize, usize), (mode, index): (i32, usize), range: i32) {
    let large = lw.min(lh) >= 3;
    let count = if lw == lh && lw <= 3 { 8 } else { 16 };
    let mut u = [0i32; 16];
    for (u, &[x, y]) in u.iter_mut().zip(&super::aps::scan(2, 2)[..count]) {
        *u = b[((y as usize) << lw) + x as usize]
    }

    let output = secondary_samples(&u[..count], (mode, index), large, range);
    let size = if large { 8 } else { 4 };
    for y in 0..size {
        for x in 0..size {
            // Modes near the vertical direction have a transposed output.
            let (i, j) = if mode <= 34 { (x, y) } else { (y, x) };
            let k = match j {
                0..4 => i + j * size,
                _ if i < 4 => 32 + i + (j - 4) * 4,
                _ => continue,
            };
            b[(y << lw) + x] = output(k)
        }
    }
}
fn secondary_samples(
    u: &[i32],
    (mode, index): (i32, usize),
    large: bool,
    range: i32,
) -> impl Fn(usize) -> i32 + '_ {
    let set = match mode {
        ..0 | 56.. => 1,
        0..=1 => 0,
        2..=12 => 1,
        13..=23 | 45..=55 => 2,
        _ => 3,
    };
    let most = (1 << range) - 1;
    move |i: usize| {
        let sum: i32 = (0..u.len())
            .map(|j| {
                let f = if large {
                    LOW48[set][index][j][i]
                } else {
                    LOW16[set][index][j][i]
                };
                (f as i32).wrapping_mul(u[j])
            })
            .fold(0, i32::wrapping_add);
        (sum.wrapping_add(64) >> 7).clamp(-most - 1, most)
    }
}
#[test]
fn tables_match_the_first_rows() {
    // Values of H.266 (1174) and (1177) away from those that define them.
    assert_eq!(ODD2, [[83, 36], [36, -83]]);
    assert_eq!(ODD4[1], [75, -18, -89, -50]);
    assert_eq!(ODD8[1], [87, 57, 9, -43, -80, -90, -70, -25]);
    assert_eq!(SINES4[1], [74, 74, 0, -74]);
    assert_eq!(SINES4[2], [84, -29, -74, 55]);
    assert_eq!(SINES8[1], [46, 78, 86, 71, 32, -17, -60, -85]);
}
#[test]
fn constant_blocks() {
    let mut b = [0; 4096];
    for (lw, lh) in [(6, 6), (2, 5), (0, 4), (4, 0), (3, 1)] {
        b[0] = 1 << 10;
        inverse(&mut b, (lw, lh), (1, 1), Default::default(), 10, 15);
        let first = b[0];
        assert!(first > 0 && b[..1 << (lw + lh)].iter().all(|&v| v == first));
        b.fill(0)
    }
}
