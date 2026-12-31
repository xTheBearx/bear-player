//! Transform, interpolation and edge filter.
use crate::simd::vectorized;

/// A product with a fraction of 16 bits.
#[inline(always)]
fn by(a: i32, b: i32) -> i32 {
    a.wrapping_mul(b) >> 16
}

/// One column of the integer transform.
#[inline(always)]
fn column(t: [i32; 8], round: i32) -> [i32; 8] {
    let a = by(t[1], 64277) + by(t[7], 12785);
    let b = by(t[1], 12785) - by(t[7], 64277);
    let c = by(t[3], 54491) + by(t[5], 36410);
    let d = by(t[5], 54491) - by(t[3], 36410);
    let (ad, bd) = (by(a - c, 46341), by(b - d, 46341));
    let (cd, dd) = (a + c, b + d);
    let e = by(t[0] + t[4], 46341) + round;
    let f = by(t[0] - t[4], 46341) + round;
    let g = by(t[2], 60547) + by(t[6], 25080);
    let h = by(t[2], 25080) - by(t[6], 60547);
    let (ed, gd) = (e - g, e + g);
    let (add, bdd) = (f + ad, bd - h);
    let (fd, hd) = (f - ad, bd + h);
    [
        gd + cd,
        add + hd,
        add - hd,
        ed + dd,
        ed - dd,
        fd + bdd,
        fd - bdd,
        gd - cd,
    ]
}

/// Eight transforms side by side.
#[inline(always)]
fn pass(v: &mut [[i32; 8]; 8], round: i32) {
    for i in 0..8 {
        let t: [i32; 8] = std::array::from_fn(|k| v[k][i]);
        let out = column(t, round);
        for (v, o) in v.iter_mut().zip(out) {
            v[i] = o
        }
    }
}
vectorized! {
/// Transform a block whose rows and columns are exchanged. Early streams end
/// blocks before coefficients that follow, which then do not count.
pub fn inverse(out: &mut [u8], stride: usize, block: &[i16; 64], reach: u8, intra: bool) {
    let mut v = [[0i32; 8]; 8];
    let n = if reach > 10 || intra && reach == 1 { 8 } else { 4 };
    for (v, c) in v.iter_mut().zip(block.as_chunks::<8>().0).take(n) {
        for (v, c) in v[..n].iter_mut().zip(c) {
            *v = *c as i32
        }
    }
    pass(&mut v, 0);
    let mut t = [[0i32; 8]; 8];
    for (y, t) in t.iter_mut().enumerate() {
        for (x, t) in t.iter_mut().enumerate() {
            *t = v[x][y] as i16 as i32
        }
    }
    pass(&mut t, 8);
    for (out, t) in out.chunks_mut(stride).zip(&t) {
        for (o, t) in out[..8].iter_mut().zip(t) {
            let old = if intra { 128 } else { *o as i32 };
            *o = (old + (t >> 4)).clamp(0, 255) as u8
        }
    }
}
/// Add the same to all samples.
pub fn shift(out: &mut [u8; 64], by: i16) {
    for o in out {
        *o = (*o as i16 + by).clamp(0, 255) as u8
    }
}
/// Bilinear interpolation, rounded after each direction.
pub fn linear(out: &mut [u8; 64], near: &[u8], x: u16, y: u16) {
    let mut t = [[0u16; 8]; 9];
    for (t, a) in t.iter_mut().zip(near.chunks(16)) {
        for (i, t) in t.iter_mut().enumerate() {
            *t = (a[i] as u16 * (8 - x) + a[i + 1] as u16 * x + 4) >> 3
        }
    }
    for (i, out) in out.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        for (j, o) in out.iter_mut().enumerate() {
            *o = ((t[i][j] * (8 - y) + t[i + 1][j] * y + 4) >> 3) as u8
        }
    }
}
/// Interpolation with four taps in each direction.
pub fn sharp(out: &mut [u8; 64], near: &[u8; 192], start: usize, x: &[i16; 4], y: &[i16; 4]) {
    let mut t = [[0i32; 8]; 11];
    let sum = |v: [i32; 4], f: &[i16; 4]| {
        let sum = v[0] * f[0] as i32 + v[1] * f[1] as i32 + v[2] * f[2] as i32 + v[3] * f[3] as i32;
        ((sum + 64) >> 7).clamp(0, 255)
    };
    // Where no line is needed above, there may be no room for one.
    let first = if y[1] == 128 { 1 } else { 0 };
    let last = if y[1] == 128 { 9 } else { 11 };
    for i in first..last {
        let a = &near[start + 16 * i - 16..];
        if x[1] == 128 {
            for (t, a) in t[i].iter_mut().zip(a) {
                *t = *a as i32
            }
            continue;
        }
        let a: &[u8; 11] = near[start + 16 * i - 17..][..11].try_into().unwrap();
        for (j, t) in t[i].iter_mut().enumerate() {
            *t = sum([a[j], a[j + 1], a[j + 2], a[j + 3]].map(|v| v as i32), x)
        }
    }
    for (i, out) in out.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        for (j, o) in out.iter_mut().enumerate() {
            *o = if y[1] == 128 {
                t[i + 1][j]
            } else {
                sum([t[i][j], t[i + 1][j], t[i + 2][j], t[i + 3][j]], y)
            } as u8
        }
    }
}
}
/// Twelve by twelve samples in lines of sixteen, repeated beyond the borders.
pub fn window(plane: &[u8], [w, h]: [i32; 2], [x, y]: [i32; 2], out: &mut [u8; 192]) {
    let inside = x >= 0 && x + 12 <= w;
    for (i, out) in out.as_chunks_mut::<16>().0.iter_mut().enumerate() {
        let line = (y + i as i32).clamp(0, h - 1) * w;
        let line = &plane[line as usize..][..w as usize];
        if inside {
            out[..12].copy_from_slice(&line[x as usize..][..12]);
            continue;
        }
        for (j, o) in out[..12].iter_mut().enumerate() {
            *o = line[(x + j as i32).clamp(0, w - 1) as usize]
        }
    }
}
/// Smooth the edges of blocks that a window crosses.
pub fn deblock(near: &mut [u8; 192], [x, y]: [usize; 2], limit: i32) {
    let mut edge = |at: usize, step: usize| {
        let p = [0, 1, 2, 3].map(|k| near[at + k * step - 2 * step] as i32);
        let v = (p[0] - p[3] + 3 * (p[2] - p[1]) + 4) >> 3;
        // Strong steps are taken for part of the picture.
        let v = v.signum() * v.abs().min(2 * limit - v.abs()).max(0);
        near[at - step] = (p[1] + v).clamp(0, 255) as u8;
        near[at] = (p[2] - v).clamp(0, 255) as u8;
    };
    if x > 0 {
        (0..12).for_each(|i| edge(16 * i + 10 - x, 1))
    }
    if y > 0 {
        (0..12).for_each(|i| edge(16 * (10 - y) + i, 16))
    }
}
/// How much every other sample of a block differs.
pub fn variance(near: &[u8]) -> i32 {
    let (mut sum, mut squares) = (0, 0);
    for row in near.chunks(16).step_by(2).take(4) {
        for v in row[..8].iter().step_by(2) {
            sum += *v as i32;
            squares += *v as i32 * *v as i32
        }
    }
    (16 * squares - sum * sum) >> 8
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_blocks_stay_flat() {
        let mut block = [0; 64];
        block[0] = 320;
        let mut out = [0; 64];
        inverse(&mut out, 8, &block, 1, true);
        assert_eq!(out, [138; 64]);
        inverse(&mut out, 8, &block, 2, false);
        assert_eq!(out, [148; 64]);
        let near = [77; 192];
        for x in 0..8 {
            for set in &super::super::FILTERS {
                sharp(&mut out, &near, 34, &set[x], &set[7 - x]);
                assert_eq!(out, [77; 64]);
            }
            linear(&mut out, &near[34..], x as u16, 7 - x as u16);
            assert_eq!(out, [77; 64]);
        }
        assert_eq!(variance(&near[34..]), 0);
    }
    #[test]
    fn small_steps_are_smoothed() {
        let mut near = [100; 192];
        for row in near.chunks_mut(16) {
            row[7..].fill(108)
        }
        let strong = near;
        deblock(&mut near, [3, 0], 8);
        assert_eq!(near[4..10], [100, 100, 102, 106, 108, 108]);
        near = strong;
        // Half the strength of a step is too much for this limit.
        deblock(&mut near, [3, 0], 1);
        assert_eq!(near, strong);
    }
}
