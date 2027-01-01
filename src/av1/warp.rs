//! Warped motion (sections 7.11.3.5 to 7.11.3.8 of the specification).
use super::block::Block;
use super::mvpred::round_signed;
use super::tables::*;
use crate::simd::vectorized;

/// Shears equivalent to an affine transformation.
#[derive(Clone, Copy)]
pub struct Shear {
    alpha: i32,
    beta: i32,
    gamma: i32,
    delta: i32,
}
fn round_signed_wide(v: i64, n: u32) -> i64 {
    let r = v.wrapping_abs().wrapping_add(1 << n >> 1) >> n;
    if v < 0 { -r } else { r }
}
/// Shift and factor that stand for a division.
fn divisor(d: i64) -> (u32, i64) {
    let a = d.unsigned_abs().max(1);
    let n = a.ilog2();
    let e = a - (1 << n);
    let f = if n > 8 {
        (e + (1 << (n - 8) >> 1)) >> (n - 8)
    } else {
        e << (8 - n)
    };
    let v = DIV_LUT[f as usize] as i64;
    (n + 14, if d < 0 { -v } else { v })
}
/// Split a transformation, or nothing when it is too strong.
pub fn shear(p: &[i32; 6]) -> Option<Shear> {
    if p[2] <= 0 {
        return None;
    }
    let limit = |v: i64| v.clamp(-32768, 32767) as i32;
    let reduce = |v: i32| round_signed(v, 6) << 6;
    let (shift, factor) = divisor(p[2] as i64);
    let v = (p[4] as i64) << 16;
    let gamma = limit(round_signed_wide(v.wrapping_mul(factor), shift));
    let w = p[3] as i64 * p[4] as i64;
    let delta = p[5] as i64 - round_signed_wide(w.wrapping_mul(factor), shift) - 65536;
    let s = Shear {
        alpha: reduce(limit(p[2] as i64 - 65536)),
        beta: reduce(limit(p[3] as i64)),
        gamma: reduce(gamma),
        delta: reduce(limit(delta)),
    };
    let valid = 4 * s.alpha.abs() + 7 * s.beta.abs() < 65536
        && 4 * s.gamma.abs() + 4 * s.delta.abs() < 65536;
    valid.then_some(s)
}
/// Fit a transformation to the motion of neighbouring blocks.
pub fn estimate(b: &Block, samples: &[[i32; 4]]) -> Option<[i32; 6]> {
    let mid_y = (b.row * 4 + b.h4 * 2) as i32 - 1;
    let mid_x = (b.col * 4 + b.w4 * 2) as i32 - 1;
    let mv = b.mi.mv[0];
    let (suy, sux) = (mid_y * 8, mid_x * 8);
    let (duy, dux) = (suy + mv.y as i32, sux + mv.x as i32);

    let mut p = fit(samples, [suy, sux, duy, dux])?;
    let (mx, my) = (mid_x as i64, mid_y as i64);
    let vx = mv.x as i64 * 8192 - (mx * (p[2] - 65536) as i64 + my * p[3] as i64);
    let vy = mv.y as i64 * 8192 - (mx * p[4] as i64 + my * (p[5] - 65536) as i64);
    p[0] = vx.clamp(-(1 << 23), (1 << 23) - 1) as i32;
    p[1] = vy.clamp(-(1 << 23), (1 << 23) - 1) as i32;
    shear(&p).map(|_| p)
}

fn fit(samples: &[[i32; 4]], [suy, sux, duy, dux]: [i32; 4]) -> Option<[i32; 6]> {
    let mut a = [0i32; 3];
    let (mut bx, mut by) = ([0i32; 2], [0i32; 2]);
    for v in samples {
        let (sy, sx, dy, dx) = (v[0] - suy, v[1] - sux, v[2] - duy, v[3] - dux);
        if (sx - dx).abs() >= 256 || (sy - dy).abs() >= 256 {
            continue;
        }
        let product = |a: i32, b: i32| ((a * b) >> 2) + a + b;
        a[0] += product(sx, sx) + 8;
        a[1] += product(sx, sy) + 4;
        a[2] += product(sy, sy) + 8;
        bx[0] += product(sx, dx) + 8;
        bx[1] += product(sy, dx) + 4;
        by[0] += product(sx, dy) + 4;
        by[1] += product(sy, dy) + 8;
    }

    solve(a.map(i64::from), bx.map(i64::from), by.map(i64::from))
}
fn solve(a: [i64; 3], bx: [i64; 2], by: [i64; 2]) -> Option<[i32; 6]> {
    let det = a[0] * a[2] - a[1] * a[1];
    if det == 0 {
        return None;
    }
    let (shift, mut factor) = divisor(det);
    let mut shift = shift as i32 - 16;
    if shift < 0 {
        factor <<= -shift;
        shift = 0;
    }
    let divide = |v: i64, around: i32| {
        // The product may need more than 64 bits.
        let v = v as i128 * factor as i128;
        let r = (v.abs() + (1 << shift >> 1)) >> shift;
        let r = if v < 0 { -r } else { r };
        r.clamp((around - 8191) as i128, (around + 8191) as i128) as i32
    };
    let mut p = [0; 6];
    p[2] = divide(a[2] * bx[0] - a[1] * bx[1], 65536);
    p[3] = divide(-a[1] * bx[0] + a[0] * bx[1], 0);
    p[4] = divide(a[2] * by[0] - a[1] * by[1], 0);
    p[5] = divide(-a[1] * by[0] + a[0] * by[1], 65536);

    Some(p)
}
#[test]
fn warp_fit_rejects_motion_outliers_at_256() {
    assert_eq!(fit(&[[0, 0, 256, 0], [0, 0, 0, -256]], [0; 4]), None);
    assert!(fit(&[[0, 0, 255, 0]], [0; 4]).is_some());
}
vectorized! {
    /// Predict 8x8 samples from 15 rows of 15 reference samples. The result
    /// keeps `14 - round[0] - round[1]` fractional bits.
    pub fn block(src: &[u16],
        stride: usize,
        frac: [i32; 2], s: Shear, round: [u32; 2], out: &mut [[i32; 8]; 8]) {
        let mut middle = [[0i32; 8]; 15];
        let half = 1 << round[0] >> 1;
        for (y, line) in middle.iter_mut().enumerate() {
            let src = &src[y * stride..][..15];
            let sx = frac[0] + s.beta * (y as i32 - 7);
            for (x, v) in line.iter_mut().enumerate() {
                let at = ((sx + s.alpha * (x as i32 - 4) + 512) >> 10) + 64;
                let f = &WARPED[at as usize];
                let sum: i32 = (0..8).map(|i| f[i] as i32 * src[x + i] as i32).sum();
                *v = (sum + half) >> round[0];
            }
        }
        let half = 1 << round[1] >> 1;
        for (y, line) in out.iter_mut().enumerate() {
            let sy = frac[1] + s.delta * (y as i32 - 4);
            for (x, v) in line.iter_mut().enumerate() {
                let at = ((sy + s.gamma * (x as i32 - 4) + 512) >> 10) + 64;
                let f = &WARPED[at as usize];
                let sum: i32 = (0..8).map(|i| f[i] as i32 * middle[y + i][x]).sum();
                *v = (sum + half) >> round[1];
            }
        }
    }
}
