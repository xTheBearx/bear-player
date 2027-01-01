//! Fractional motion filters for half, quarter and sixteenth samples.
use super::*;

vectorized! {
/// Bilinear half sample positions. `low` is one when halves round down.
pub(super) fn half(t: &mut Target, src: &[u8], stride: usize, half: [bool; 2], low: u16) {
    let (w, h) = (t.w, t.h);
    for (i, out) in t.data.chunks_mut(t.stride).take(h).enumerate() {
        let out = &mut out[..w];
        let a = &src[i * stride..][..w + half[0] as usize];
        match half {
            [false, false] => out.copy_from_slice(a),
            [true, false] => {
                for (o, (a, b)) in out.iter_mut().zip(a.iter().zip(&a[1..])) {
                    *o = ((*a as u16 + *b as u16 + 1 - low) >> 1) as u8
                }
            }
            [false, true] => {
                let b = &src[(i + 1) * stride..][..w];
                for (o, (a, b)) in out.iter_mut().zip(a.iter().zip(b)) {
                    *o = ((*a as u16 + *b as u16 + 1 - low) >> 1) as u8
                }
            }
            [true, true] => {
                let b = &src[(i + 1) * stride..][..w + 1];
                for (x, o) in out.iter_mut().enumerate() {
                    let sum = a[x] as u16 + a[x + 1] as u16 + b[x] as u16 + b[x + 1] as u16;
                    *o = ((sum + 2 - low) >> 2) as u8
                }
            }
        }
    }
}
/// The eight tap filter along rows. It sees `n + 1` samples and mirrors
/// there, so that no block needs more of its neighbours.
fn across(out: &mut [u8], src: &[u8], stride: usize, n: usize, rows: usize, low: i16) {
    for (out, row) in out.as_chunks_mut::<16>().0.iter_mut().zip(src.chunks(stride)).take(rows) {
        let mut t = [0i16; 24];
        for i in 0..=n {
            t[3 + i] = row[i] as i16
        }
        for i in 0..3 {
            t[2 - i] = t[3 + i];
            t[4 + n + i] = t[3 + n - i];
        }
        for (x, o) in out[..n].iter_mut().enumerate() {
            let a = (t[x + 3] + t[x + 4]) * 20 - (t[x + 2] + t[x + 5]) * 6;
            let b = (t[x + 1] + t[x + 6]) * 3 - (t[x] + t[x + 7]);
            *o = ((a + b + 16 - low) >> 5).clamp(0, 255) as u8
        }
    }
}
/// The same along columns.
fn down(out: &mut [u8], src: &[u8], stride: usize, n: usize, low: i16) {
    let line = |y: usize, k: usize| {
        let i = y as isize + k as isize - 3;
        let i = if i < 0 { -1 - i } else { i } as usize;
        let i = if i > n { 2 * n + 1 - i } else { i };
        &src[i * stride..][..n]
    };
    for (y, out) in out.as_chunks_mut::<16>().0.iter_mut().take(n).enumerate() {
        let l: [&[u8]; 8] = std::array::from_fn(|k| line(y, k));
        for (x, o) in out[..n].iter_mut().enumerate() {
            let t = |k: usize| l[k][x] as i16;
            let a = (t(3) + t(4)) * 20 - (t(2) + t(5)) * 6;
            let b = (t(1) + t(6)) * 3 - (t(0) + t(7));
            *o = ((a + b + 16 - low) >> 5).clamp(0, 255) as u8
        }
    }
}
/// Average with samples in rows of sixteen.
fn blend(out: &mut [u8], src: &[u8], stride: usize, n: usize, rows: usize, low: u16) {
    for (out, src) in out.as_chunks_mut::<16>().0.iter_mut().zip(src.chunks(stride)).take(rows) {
        for (o, s) in out[..n].iter_mut().zip(&src[..n]) {
            *o = ((*o as u16 + *s as u16 + 1 - low) >> 1) as u8
        }
    }
}
}
/// Quarter sample positions of a square block.
pub(super) fn quarter(
    t: &mut Target,
    (src, stride): (&[u8], usize),
    [dx, dy]: [usize; 2],
    (low, old): (u16, bool),
) {
    let n = t.w;
    if dx | dy == 0 {
        return half(t, src, stride, [false; 2], 0);
    }
    let mut out = [0; 16 * 17];
    if dx & 1 == 1 && dy != 0 && old {
        return ancient(t, (src, stride), [dx, dy], low);
    }

    interpolate(&mut out, (src, stride), [dx, dy], (n, low));
    for (o, s) in t
        .data
        .chunks_mut(t.stride)
        .zip(out.as_chunks::<16>().0.iter())
        .take(t.h)
    {
        o[..n].copy_from_slice(&s[..n])
    }
}

fn interpolate(
    out: &mut [u8; 16 * 17],
    (src, stride): (&[u8], usize),
    [dx, dy]: [usize; 2],
    (n, low): (usize, u16),
) {
    let signed = low as i16;
    if dy == 0 {
        across(out, src, stride, n, n, signed);
        if dx != 2 {
            blend(out, &src[dx / 2..], stride, n, n, low)
        }
    } else if dx == 0 {
        down(out, src, stride, n, signed);
        if dy != 2 {
            blend(out, &src[dy / 2 * stride..], stride, n, n, low)
        }
    } else {
        let mut rows = [0; 16 * 17];
        across(&mut rows, src, stride, n, n + 1, signed);
        if dx != 2 {
            blend(&mut rows, &src[dx / 2..], stride, n, n + 1, low)
        }
        down(out, &rows, 16, n, signed);
        if dy != 2 {
            blend(out, &rows[dy / 2 * 16..], 16, n, n, low)
        }
    }
}
/// Diagonal positions as libavcodec had them before 2003: the mean of all
/// four neighbours.
fn ancient(t: &mut Target, (src, stride): (&[u8], usize), [dx, dy]: [usize; 2], low: u16) {
    let n = t.w;
    let signed = low as i16;
    let [mut rows, mut columns, mut both] = [[0; 16 * 17]; 3];
    across(&mut rows, src, stride, n, n + 1, signed);
    down(&mut columns, &src[dx / 2..], stride, n, signed);
    down(&mut both, &rows, 16, n, signed);
    let near = &rows[dy / 2 * 16..];
    let full = &src[dy / 2 * stride + dx / 2..];
    for y in 0..n {
        for x in 0..n {
            let i = 16 * y + x;
            let pair = columns[i] as u16 + both[i] as u16;
            t.data[y * t.stride + x] = if dy == 2 {
                (pair + 1 - low) >> 1
            } else {
                (pair + near[i] as u16 + full[y * stride + x] as u16 + 2 - low) >> 2
            } as u8
        }
    }
}

vectorized! {
pub(super) fn sixteenth(
    out: &mut [u8], n: usize, src: &[u8], stride: usize, part: [u16; 2], round: u16,
) {
    let [x, y] = part;
    let f = [(16 - x) * (16 - y), x * (16 - y), (16 - x) * y, x * y];
    for (i, out) in out.chunks_exact_mut(n).enumerate() {
        let a = &src[i * stride..][..n + 1];
        let b = &src[(i + 1) * stride..][..n + 1];
        for (j, o) in out.iter_mut().enumerate() {
            let sum = f[0] * a[j] as u16
                + f[1] * a[j + 1] as u16
                + f[2] * b[j] as u16
                + f[3] * b[j + 1] as u16;
            *o = ((sum + round) >> 8) as u8
        }
    }
}
/// `x` counts quarter samples and `y` tells about a half one.
pub(super) fn cubic(out: &mut [u8; 256], src: &[u8], stride: usize, x: usize, y: bool) {
    let tap = |a: u8, b: u8, c: u8, d: u8| {
        ((9 * (b as i16 + c as i16) - a as i16 - d as i16 + 8) >> 4).clamp(0, 255) as u8
    };
    // Rows with one line above and two below.
    let rows = |half: bool| {
        let mut rows = [[0; 16]; 19];
        for (y, row) in rows.iter_mut().enumerate() {
            let s = &src[y * stride..][..19];
            if half {
                for (x, o) in row.iter_mut().enumerate() {
                    *o = tap(s[x], s[x + 1], s[x + 2], s[x + 3])
                }
            } else {
                row.copy_from_slice(&s[1 + x / 2..][..16])
            }
        }
        rows
    };
    let columns = |out: &mut [u8; 256], rows: &[[u8; 16]; 19]| {
        for (i, out) in out.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            if y {
                for (x, o) in out.iter_mut().enumerate() {
                    *o = tap(rows[i][x], rows[i + 1][x], rows[i + 2][x], rows[i + 3][x])
                }
            } else {
                *out = rows[i + 1]
            }
        }
    };
    columns(out, &rows(x != 0));
    if x & 1 != 0 {
        // Between a half sample and the full one next to it.
        let mut other = [0; 256];
        columns(&mut other, &rows(false));
        for (o, v) in out.iter_mut().zip(other) {
            *o = ((*o as u16 + v as u16 + 1) >> 1) as u8
        }
    }
}
}
/// Samples along any affine path.
pub(super) fn warp(
    (out, n): (&mut [u8], usize),
    p: &Plane,
    at: [i32; 2],
    (w, round): (&Warp, i32),
) {
    let bits = w.accuracy + 1;
    let s = 1 << bits;
    let [right, bottom] = p.size.map(|v| v - 1);
    for (i, out) in out.chunks_exact_mut(n).enumerate() {
        let mut v = [0, 1].map(|k| at[k].wrapping_add(w.delta[k][1].wrapping_mul(i as i32)));
        for o in out {
            let f = v.map(|v| (v >> 16) & (s - 1));
            let [x, y] = v.map(|v| v >> 16 >> bits);
            let (x0, x1) = (x.clamp(0, right), (x + 1).clamp(0, right));
            let (y0, y1) = (y.clamp(0, bottom), (y + 1).clamp(0, bottom));
            let s0 = &p.data[y0 as usize * p.stride..];
            let s1 = &p.data[y1 as usize * p.stride..];
            let row = |r: &[u8]| r[x0 as usize] as i32 * (s - f[0]) + r[x1 as usize] as i32 * f[0];
            *o = ((row(s0) * (s - f[1]) + row(s1) * f[1] + round) >> (2 * bits)) as u8;
            v = [0, 1].map(|k| v[k].wrapping_add(w.delta[k][0]))
        }
    }
}

#[test]
fn all_quarter_positions_preserve_flat_block_and_row_padding() {
    let src = [97; SIDE * SIDE];
    for pos in 0..16 {
        for old in [true, false] {
            let mut out = [0; 80];
            let mut t = Target {
                data: &mut out,
                stride: 10,
                w: 8,
                h: 8,
            };
            quarter(&mut t, (&src, SIDE), [pos % 4, pos / 4], (0, old));
            for row in out.as_chunks::<10>().0 {
                assert_eq!(&row[..8], &[97; 8]);
                assert_eq!(&row[8..], &[0; 2]);
            }
        }
    }
}
