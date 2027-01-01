//! Intra prediction (section 8.5.1).
use crate::planar::Plane;
use crate::pool::Writer;
use crate::simd::vectorized;

/// A square to predict and what surrounds it.
#[derive(Clone, Copy)]
pub struct Place {
    pub x: usize,
    pub y: usize,
    pub n: usize,
    pub left: bool,
    /// Whether the block continues to the right.
    pub right: bool,
    /// Width and height of the coded picture.
    pub limits: [usize; 2],
}

fn edges(p: &Plane<Writer<u16>>, at: Place, depth: usize) -> [u16; 98] {
    let Place { x, y, n, .. } = at;
    let mid = 1u16 << (depth - 1);
    // The left column from the bottom up, the corner and the row above.
    let mut edge = [mid - 1; 32 + 1 + 64 + 1];
    let stride = p.stride;
    if y > 0 {
        let above = p.row(y - 1);
        let wide = if n == 4 && at.right { 8 } else { n };
        let have = wide.min(at.limits[0] - x);
        edge[33..][..have].copy_from_slice(&above[x..][..have]);
        let last = edge[32 + have];
        edge[33 + have..].fill(last);
        edge[32] = if at.left { above[x - 1] } else { mid + 1 };
    }
    if at.left {
        let data = p.data.all();
        for i in 0..n {
            edge[31 - i] = data[(y + i).min(at.limits[1] - 1) * stride + x - 1];
        }
    } else {
        edge[..32].fill(mid + 1);
    }

    edge
}
/// Predict one transform block.
pub fn predict(p: &mut Plane<Writer<u16>>, at: Place, mode: u8, depth: usize) {
    let Place { x, y, n, .. } = at;

    let edge = edges(p, at, depth);
    let stride = p.stride;
    let out = p.from(x, y);
    match n {
        4 => fill::<4>(out, stride, &edge, mode, [y > 0, at.left], depth),
        8 => fill::<8>(out, stride, &edge, mode, [y > 0, at.left], depth),
        16 => fill::<16>(out, stride, &edge, mode, [y > 0, at.left], depth),
        _ => fill::<32>(out, stride, &edge, mode, [y > 0, at.left], depth),
    }
}
#[inline(always)]
fn middle(a: u16, b: u16) -> u16 {
    (a + b + 1) >> 1
}
#[inline(always)]
fn blur(a: u16, b: u16, c: u16) -> u16 {
    (a + 2 * b + c + 2) >> 2
}
vectorized! {
    fn fill<const N: usize>(
        out: &mut [u16], stride: usize, edge: &[u16; 98], mode: u8, have: [bool; 2], depth: usize,
    ) {
        let above: &[u16; 64] = edge[33..97].try_into().unwrap();
        let left = |i: usize| edge[31 - i];
        // Averages of two and three samples along the edge.
        let mut two = [0u16; 97];
        let mut three = [0u16; 97];
        if (3..9).contains(&mode) {
            let from = 32 - N;
            let to = 33 + 2 * N;
            for i in from..to {
                two[i] = middle(edge[i], edge[i + 1]);
            }
            for i in from.max(1)..to {
                three[i] = blur(edge[i - 1], edge[i], edge[i + 1]);
            }
        }
        let lines = out.chunks_mut(stride).take(N);
        match mode {
            0 => {
                let up: u32 = above[..N].iter().map(|&v| v as u32).sum();
                let side: u32 = edge[32 - N..32].iter().map(|&v| v as u32).sum();
                let n = N as u32;
                let v = match have {
                    [true, true] => (up + side + n) / (2 * n),
                    [true, false] => (up + n / 2) / n,
                    [false, true] => (side + n / 2) / n,
                    _ => 1 << (depth - 1),
                };
                for o in lines {
                    o[..N].fill(v as u16);
                }
            }
            1 => {
                for o in lines {
                    o[..N].copy_from_slice(&above[..N]);
                }
            }
            2 => {
                for (i, o) in lines.enumerate() {
                    o[..N].fill(left(i));
                }
            }
            // Down and left from the row above.
            3 => {
                three[32 + 2 * N] = above[2 * N - 1];
                for (i, o) in lines.enumerate() {
                    o[..N].copy_from_slice(&three[34 + i..][..N]);
                }
            }
            // Down and right.
            4 => {
                for (i, o) in lines.enumerate() {
                    o[..N].copy_from_slice(&three[32 - i..][..N]);
                }
            }
            5 => {
                for (i, o) in lines.enumerate() {
                    let from = if i % 2 == 0 { &two } else { &three };
                    // The first samples come from the left column.
                    let k = i / 2;
                    let at = 32 - k;
                    o[..N].copy_from_slice(&from[at..][..N]);
                    for j in 0..k {
                        o[j] = three[33 - i + 2 * j];
                    }
                }
            }
            6 => {
                for (i, o) in lines.enumerate() {
                    for j in 0..N {
                        o[j] = if j > 2 * i + 1 {
                            three[31 + j - 2 * i]
                        } else if j % 2 == 0 {
                            two[31 + j / 2 - i]
                        } else {
                            three[32 + j / 2 - i]
                        };
                    }
                }
            }
            7 => {
                let last = left(N - 1);
                for (i, o) in lines.enumerate() {
                    for (j,value) in o[..N].iter_mut().enumerate() {
                        let k = i + j / 2;
                        *value = if k >= N - 1 {
                            last
                        } else if j % 2 == 0 {
                            two[30 - k]
                        } else if k == N - 2 {
                            blur(left(N - 2), last, last)
                        } else {
                            three[30 - k]
                        };
                    }
                }
            }
            8 => {
                for (i, o) in lines.enumerate() {
                    let k = i / 2;
                    if i % 2 == 0 {
                        o[..N].copy_from_slice(&two[33 + k..][..N]);
                    } else {
                        o[..N].copy_from_slice(&three[34 + k..][..N]);
                    }
                }
            }
            _ => {
                let max = (1i32 << depth) - 1;
                for (i, o) in lines.enumerate() {
                    let d = left(i) as i32 - edge[32] as i32;
                    for (o, &a) in o[..N].iter_mut().zip(&above[..N]) {
                        *o = (a as i32 + d).clamp(0, max) as u16;
                    }
                }
            }
        }
    }
}
