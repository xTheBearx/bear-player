// Intra prediction, ITU-T H.264 section 8.3. `at` is the first sample of the
// predicted block and `stride` the distance of its lines, which is doubled
// for field macroblocks.
use super::sample::Sample;

/// Available neighbours of a block.
#[derive(Clone, Copy, Default, Debug)]
pub struct Near {
    pub left: bool,
    pub top: bool,
    pub right: bool,
    pub corner: bool,
}
#[inline(always)]
fn mean3(a: i32, b: i32, c: i32) -> i32 {
    (a + 2 * b + c + 2) >> 2
}
/// Edge samples in one row: left from bottom to top, corner, then top.
type Edge = [i32; 25];

/// Directional prediction shared by 4x4 and 8x8 blocks. Returns None when a
/// required neighbour is missing.
#[inline(always)]
fn directional<const N: usize>(e: &Edge, mode: u8, near: Near, half: i32) -> Option<[[i32; N]; N]> {
    let top = |i: usize| e[N + 1 + i];
    let left = |i: usize| e[N - 1 - i];
    let three = |i: usize| mean3(e[i - 1], e[i], e[i + 1]);
    let two = |i: usize| (e[i] + e[i + 1] + 1) >> 1;
    let mut o = [[0; N]; N];
    let each = |o: &mut [[i32; N]; N], f: &dyn Fn(usize, usize) -> i32| {
        for (y, row) in o.iter_mut().enumerate() {
            for (x, v) in row.iter_mut().enumerate() {
                *v = f(x, y)
            }
        }
    };
    let needed = match mode {
        0 | 3 | 7 => near.top,
        1 | 8 => near.left,
        2 => true,
        _ => near.top && near.left && near.corner,
    };
    if !needed {
        return None;
    }
    match mode {
        0 => o = [std::array::from_fn(top); N],
        1 => o = std::array::from_fn(|y| [left(y); N]),
        2 => {
            let sum = |f: &dyn Fn(usize) -> i32| (0..N).map(f).sum::<i32>();
            let n = N as i32;
            let v = match (near.top, near.left) {
                (true, true) => (sum(&top) + sum(&left) + n) / (2 * n),
                (true, false) => (sum(&top) + n / 2) / n,
                (false, true) => (sum(&left) + n / 2) / n,
                _ => half,
            };
            o = [[v; N]; N]
        }
        3 => {
            // Every diagonal has one value.
            let line: [i32; 16] = std::array::from_fn(|i| {
                if i + 2 < 2 * N {
                    three(N + 2 + i)
                } else {
                    mean3(top(2 * N - 2), top(2 * N - 1), top(2 * N - 1))
                }
            });
            o = std::array::from_fn(|y| std::array::from_fn(|x| line[x + y]))
        }
        4 => {
            let line: [i32; 16] =
                std::array::from_fn(|i| if i < 2 * N - 1 { three(i + 1) } else { 0 });
            o = std::array::from_fn(|y| std::array::from_fn(|x| line[N - 1 + x - y]))
        }
        5 => each(&mut o, &|x, y| {
            if 2 * x + 1 < y {
                three(N + 1 + 2 * x - y)
            } else if (2 * x + y) % 2 == 0 {
                two(N + x - y / 2)
            } else {
                three(N + x - y / 2)
            }
        }),
        6 => each(&mut o, &|x, y| {
            if 2 * y + 1 < x {
                three(N - 1 + x - 2 * y)
            } else if x % 2 == 0 {
                two(N - 1 + x / 2 - y)
            } else {
                three(N + x / 2 - y)
            }
        }),
        7 => each(&mut o, &|x, y| {
            let i = N + 1 + x + y / 2;
            if y % 2 == 0 { two(i) } else { three(i + 1) }
        }),
        8 => each(&mut o, &|x, y| {
            let k = y + x / 2;
            if x + 2 * y > 2 * N - 3 {
                left(N - 1)
            } else if x + 2 * y == 2 * N - 3 {
                mean3(left(N - 2), left(N - 1), left(N - 1))
            } else if x % 2 == 0 {
                two(N - 2 - k)
            } else {
                three(N - 2 - k)
            }
        }),
        _ => return None,
    }
    Some(o)
}
#[inline(always)]
fn gather<P: Sample, const N: usize>(p: &[P], at: usize, stride: usize, near: Near) -> Edge {
    let mut e = [0; 25];
    if near.left {
        for y in 0..N {
            e[N - 1 - y] = p[at + y * stride - 1].int()
        }
    }
    if near.corner {
        e[N] = p[at - stride - 1].int()
    }
    if near.top {
        let n = if near.right { 2 * N } else { N };
        for (v, s) in e[N + 1..].iter_mut().zip(&p[at - stride..at - stride + n]) {
            *v = s.int()
        }
        if !near.right {
            let last = e[2 * N];
            e[2 * N + 1..3 * N + 1].fill(last)
        }
    }
    e
}
fn store<P: Sample, const N: usize>(p: &mut [P], at: usize, stride: usize, o: &[[i32; N]; N]) {
    for (line, row) in p[at..].chunks_mut(stride).zip(o) {
        for (p, &v) in line[..N].iter_mut().zip(row) {
            *p = P::clip(v, i32::MAX)
        }
    }
}
pub fn four<P: Sample>(
    p: &mut [P],
    at: usize,
    stride: usize,
    mode: u8,
    near: Near,
    max: i32,
) -> Option<()> {
    let e = gather::<P, 4>(p, at, stride, near);
    store(
        p,
        at,
        stride,
        &directional::<4>(&e, mode, near, (max + 1) / 2)?,
    );
    Some(())
}
pub fn eight<P: Sample>(
    p: &mut [P],
    at: usize,
    stride: usize,
    mode: u8,
    near: Near,
    max: i32,
) -> Option<()> {
    let e = gather::<P, 8>(p, at, stride, near);
    // Smooth the edge, using only what is available.
    let mut f = e;
    if near.left {
        for i in 1..7 {
            f[i] = mean3(e[i - 1], e[i], e[i + 1])
        }
        f[0] = mean3(e[1], e[0], e[0]);
        f[7] = mean3(e[6], e[7], if near.corner { e[8] } else { e[7] })
    }
    if near.corner {
        let before = if near.left { e[7] } else { e[8] };
        let after = if near.top { e[9] } else { e[8] };
        f[8] = mean3(before, e[8], after)
    }
    if near.top {
        f[9] = mean3(if near.corner { e[8] } else { e[9] }, e[9], e[10]);
        for i in 10..24 {
            f[i] = mean3(e[i - 1], e[i], e[i + 1])
        }
        f[24] = mean3(e[23], e[24], e[24])
    }
    store(
        p,
        at,
        stride,
        &directional::<8>(&f, mode, near, (max + 1) / 2)?,
    );
    Some(())
}
fn rows<P: Sample>(p: &mut [P], at: usize, stride: usize, w: usize, h: usize, v: i32) {
    for line in p[at..].chunks_mut(stride).take(h) {
        line[..w].fill(P::clip(v, i32::MAX))
    }
}
/// Copy the line above, or repeat the sample to the left of every line.
pub fn straight<P: Sample>(
    p: &mut [P],
    at: usize,
    stride: usize,
    (w, h): (usize, usize),
    down: bool,
) {
    for y in 0..h {
        let line = at + y * stride;
        if down {
            p.copy_within(at - stride..at - stride + w, line)
        } else {
            let v = p[line - 1];
            p[line..line + w].fill(v)
        }
    }
}
/// Fit a plane through the edges of a 16x16, 8x8, or 8x16 block.
fn plane<P: Sample>(p: &mut [P], at: usize, stride: usize, (w, h): (usize, usize), max: i32) {
    let top = |i: usize| p[at + i - stride - 1].int();
    let left = |i: usize| p[at + i * stride - stride - 1].int();
    let slope = |n: usize, f: &dyn Fn(usize) -> i32| {
        let half = n / 2;
        let sum: i32 = (1..=half)
            .map(|i| i as i32 * (f(half + i) - f(half - i)))
            .sum();
        if n == 16 {
            (5 * sum + 32) >> 6
        } else {
            (34 * sum + 32) >> 6
        }
    };
    let (b, c) = (slope(w, &top), slope(h, &left));
    let a = 16 * (left(h) + top(w)) + 16;
    let mut start = a - b * (w as i32 / 2 - 1) - c * (h as i32 / 2 - 1);
    for line in p[at..].chunks_mut(stride).take(h) {
        let mut v = start;
        for p in &mut line[..w] {
            *p = P::clip(v >> 5, max);
            v += b
        }
        start += c
    }
}
pub fn sixteen<P: Sample>(
    p: &mut [P],
    at: usize,
    stride: usize,
    mode: u8,
    near: Near,
    max: i32,
) -> Option<()> {
    match mode {
        0 if near.top => straight(p, at, stride, (16, 16), true),
        1 if near.left => straight(p, at, stride, (16, 16), false),
        2 => {
            let top = || p[at - stride..][..16].iter().map(|v| v.int()).sum::<i32>();
            let left = || (0..16).map(|y| p[at + y * stride - 1].int()).sum::<i32>();
            let v = match (near.top, near.left) {
                (true, true) => (top() + left() + 16) >> 5,
                (true, false) => (top() + 8) >> 4,
                (false, true) => (left() + 8) >> 4,
                _ => (max + 1) / 2,
            };
            rows(p, at, stride, 16, 16, v)
        }
        3 if near.top && near.left && near.corner => plane(p, at, stride, (16, 16), max),
        _ => return None,
    }
    Some(())
}
/// Chroma prediction for 4:2:0 and 4:2:2. Constrained prediction beside a
/// macroblock pair can make only one half of the left edge available.
#[allow(clippy::too_many_arguments)]
pub fn chroma<P: Sample>(
    p: &mut [P],
    at: usize,
    stride: usize,
    h: usize,
    mode: u8,
    near: Near,
    left: [bool; 2],
    max: i32,
) -> Option<()> {
    match mode {
        0 => {
            for y in (0..h).step_by(4) {
                for x in [0, 4] {
                    let at = at + y * stride + x;
                    let top = || {
                        let i = at - y * stride - stride;
                        p[i..i + 4].iter().map(|v| v.int()).sum::<i32>()
                    };
                    let side = || {
                        (0..4)
                            .map(|i| p[at - x + i * stride - 1].int())
                            .sum::<i32>()
                    };
                    let ok = left[2 * y / h];
                    // Corner blocks prefer their own edge over an average.
                    let v = match (near.top, ok) {
                        (false, false) => (max + 1) / 2,
                        (true, true) if (x > 0) == (y > 0) => (top() + side() + 4) >> 3,
                        (true, true) if x > 0 => (top() + 2) >> 2,
                        (_, true) => (side() + 2) >> 2,
                        _ => (top() + 2) >> 2,
                    };
                    rows(p, at, stride, 4, 4, v)
                }
            }
        }
        1 if near.left => straight(p, at, stride, (8, h), false),
        2 if near.top => straight(p, at, stride, (8, h), true),
        3 if near.top && near.left && near.corner => plane(p, at, stride, (8, h), max),
        _ => return None,
    }
    Some(())
}

#[test]
fn directions() {
    // A picture whose samples depend only on x + 2y keeps that slope in the
    // plane mode, and flat edges give flat blocks for every mode.
    let mut p: Vec<u8> = (0..24 * 24).map(|i| (i % 24 + i / 24 * 2) as u8).collect();
    let near = Near {
        left: true,
        top: true,
        right: true,
        corner: true,
    };
    let want = p.clone();
    sixteen(&mut p, 25, 24, 3, near, 255).unwrap();
    assert_eq!(p, want);
    for mode in 0..9 {
        let mut p = vec![77u16; 24 * 24];
        for y in 0..8 {
            p[25 + y * 24..33 + y * 24].fill(9)
        }
        eight(&mut p, 25, 24, mode, near, 1023).unwrap();
        four(&mut p, 25 + 24 * 8, 24, mode, near, 1023).unwrap();
        assert!(p[25..33].iter().all(|&v| v == 77), "mode {mode}");
    }
    assert!(
        four(
            &mut p,
            25,
            24,
            4,
            Near {
                corner: false,
                ..near
            },
            255
        )
        .is_none()
    );
}
