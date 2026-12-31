//! Intra prediction (RFC 6386 section 12).
use super::*;
use crate::simd::vectorized;

/// Predict N x N samples of a macroblock from the ones around it.
pub(super) fn whole(p: &mut Plane<&mut [u16]>, (x, y): (usize, usize), n: usize, mode: u8) {
    if n == 16 {
        fill::<16>(p.data, p.stride, x, y, mode);
    } else {
        fill::<8>(p.data, p.stride, x, y, mode);
    }
}
vectorized! {
    fn fill<const N: usize>(data: &mut [u16], stride: usize, x: usize, y: usize, mode: u8) {
        let at = y * stride + x;
        let (mut above, mut left) = ([127i16; N], [129i16; N]);
        let mut corner = if y == 0 { 127 } else { 129 };
        if y > 0 {
            for (a, v) in above.iter_mut().zip(&data[at - stride..]) {
                *a = *v as i16;
            }
        }
        if x > 0 {
            for (l, line) in left.iter_mut().zip(data[at - 1..].chunks(stride)) {
                *l = line[0] as i16;
            }
            if y > 0 {
                corner = data[at - stride - 1] as i16;
            }
        }
        let (mut sum, mut count) = (0, 0);
        for (values, present) in [(&above, y > 0), (&left, x > 0)] {
            if present {
                sum += values.iter().sum::<i16>();
                count += N as i16;
            }
        }
        let average = if count > 0 { (sum + count / 2) / count } else { 128 };
        for (line, l) in data[at..].chunks_mut(stride).zip(left) {
            let line = &mut line[..N];
            match mode {
                DC_PRED => line.fill(average as u16),
                V_PRED => {
                    for (o, a) in line.iter_mut().zip(above) {
                        *o = a as u16;
                    }
                }
                H_PRED => line.fill(l as u16),
                _ => {
                    for (o, a) in line.iter_mut().zip(above) {
                        *o = (l + a - corner).clamp(0, 255) as u16;
                    }
                }
            }
        }
    }
}
const fn blur(i: i32) -> u8 {
    (i + 6) as u8
}
const fn average(i: i32) -> u8 {
    (16 + i + 6) as u8
}
const fn tilt(z: i32, s: i32) -> u8 {
    if z < 0 {
        blur(s * (z + 1))
    } else if z % 2 == 1 {
        blur(s * ((z + 1) / 2))
    } else if s > 0 {
        average(z / 2)
    } else {
        average(-z / 2 - 1)
    }
}

const fn oblique(mode: usize, x: i32, y: i32) -> u8 {
    match mode {
        7 if x == 3 && y >= 2 => blur(y + 4),
        7 if y % 2 == 0 => average(x + y / 2 + 1),
        7 => blur(x + y / 2 + 2),
        8 => tilt(2 * y - x, -1),
        _ if x % 2 == 0 => average(-y - x / 2 - 2),
        _ => blur(-y - x / 2 - 2),
    }
}
/// Position in the averages of the samples around a 4x4 block. Samples are
/// numbered from the corner, up to 8 for those above and down for the left.
const fn source(mode: usize, x: i32, y: i32) -> u8 {
    match mode {
        2 => blur(x + 1),
        3 => blur(-y - 1),
        4 => blur(x + y + 2),
        5 => blur(x - y),
        6 => tilt(2 * x - y, 1),
        _ => oblique(mode, x, y),
    }
}
static SOURCES: [[u8; 16]; 10] = {
    let mut t = [[0; 16]; 10];
    let mut i = 32;
    while i < 160 {
        t[i / 16][i % 16] = source(i / 16, i as i32 % 4, i as i32 % 16 / 4);
        i += 1;
    }
    t
};

fn edges(data: &[u16], stride: usize, (x, y): (usize, usize), width: usize) -> [u16; 17] {
    let at = y * stride + x;
    // From the lowest sample on the left to the last one above, with both
    // ends repeated.
    let mut e = [127u16; 17];
    for i in 0..4 {
        e[6 - i] = if x == 0 {
            129
        } else {
            data[at + i * stride - 1]
        };
    }
    if y > 0 {
        e[7] = if x == 0 { 129 } else { data[at - stride - 1] };
        e[8..12].copy_from_slice(&data[at - stride..][..4]);
        // Blocks on the right side all use the macroblock above.
        let row = if x % 16 == 12 { y / 16 * 16 } else { y };
        if row > 0 {
            let line = &data[(row - 1) * stride..][..width];
            for i in 4..8 {
                e[8 + i] = line[(x + i).min(width - 1)];
            }
        }
    }
    let [low, high] = [e[3], e[15]];
    e[..3].fill(low);
    e[16] = high;

    e
}
fn directional(mode: u8, e: &[u16; 17]) -> [u16; 16] {
    let mut out = [0; 16];
    match mode {
        DC_PRED => {
            let sum: u16 = e[3..7].iter().chain(&e[8..12]).sum();
            out.fill((sum + 4) >> 3);
        }
        TM_PRED => {
            for (i, o) in out.iter_mut().enumerate() {
                let v = e[6 - i / 4] as i32 + e[8 + i % 4] as i32 - e[7] as i32;
                *o = v.clamp(0, 255) as u16;
            }
        }
        _ => {
            let mut t = [0; 32];
            for k in 0..15 {
                t[k] = (e[k] + 2 * e[k + 1] + e[k + 2] + 2) >> 2;
                t[16 + k] = (e[k + 1] + e[k + 2] + 1) >> 1;
            }
            for (o, s) in out.iter_mut().zip(&SOURCES[mode as usize % 10]) {
                *o = t[*s as usize & 31];
            }
        }
    }

    out
}
/// Predict a 4x4 block of a picture that is `width` samples wide.
pub(super) fn small(p: &mut Plane<&mut [u16]>, (x, y): (usize, usize), width: usize, mode: u8) {
    let (stride, data) = (p.stride, &mut *p.data);
    let at = y * stride + x;

    let e = edges(data, stride, (x, y), width);
    let out = directional(mode, &e);
    for (line, o) in data[at..]
        .chunks_mut(stride)
        .zip(out.as_chunks::<4>().0.iter())
    {
        line[..4].copy_from_slice(o);
    }
}

#[test]
fn missing_edges_and_right_column_come_from_macroblock_boundary() {
    let data: [u16; 512] = std::array::from_fn(|i| i as u16);
    let e = edges(&data, 16, (0, 0), 16);
    assert_eq!(e[..7], [129; 7]);
    assert_eq!(e[7..], [127; 10]);
    let right = edges(&data, 16, (12, 20), 16);
    assert_eq!(right[8..12], [316, 317, 318, 319]);
    assert_eq!(right[12..], [255; 5]);
}
