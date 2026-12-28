// Prediction from neighbouring samples, H.266 8.4.5.2.
use super::tables::*;
pub const PLANAR: i32 = 0;
pub const DC: i32 = 1;
pub const ACROSS: i32 = 18;
pub const DOWN: i32 = 50;
/// Chroma predicted from luma with both, the left or the top neighbours.
pub const LINEAR: i32 = 81;
/// Longest row of neighbours: two blocks, reference lines and what wide
/// angles read past the end.
const LONG: usize = 208;
/// Neighbours of a block. Both rows start with the corner and those of
/// reference line `line` with samples beyond it.
#[derive(Clone)]
pub struct Border {
    pub left: [u16; LONG],
    pub top: [u16; LONG],
    pub line: usize,
}
impl Default for Border {
    fn default() -> Self {
        Self {
            left: [0; LONG],
            top: [0; LONG],
            line: 0,
        }
    }
}
fn smooth(row: &mut [u16; LONG], n: usize, before: u16) {
    let mut last = before as u32;
    for i in 0..n {
        let v = row[i] as u32;
        row[i] = ((last + 2 * v + row[i + 1] as u32 + 2) >> 2) as u16;
        last = v
    }
}
/// Angles of the modes counted from the vertical one.
const ANGLES: [i32; 31] = [
    0, 1, 2, 3, 4, 6, 8, 10, 12, 14, 16, 18, 20, 23, 26, 29, 32, 35, 39, 45, 51, 57, 64, 73, 86,
    102, 128, 171, 256, 341, 512,
];
/// Sharp and smooth filters for positions between samples.
const SHARP: [[i32; 4]; 32] = [
    [0, 64, 0, 0],
    [-1, 63, 2, 0],
    [-2, 62, 4, 0],
    [-2, 60, 7, -1],
    [-2, 58, 10, -2],
    [-3, 57, 12, -2],
    [-4, 56, 14, -2],
    [-4, 55, 15, -2],
    [-4, 54, 16, -2],
    [-5, 53, 18, -2],
    [-6, 52, 20, -2],
    [-6, 49, 24, -3],
    [-6, 46, 28, -4],
    [-5, 44, 29, -4],
    [-4, 42, 30, -4],
    [-4, 39, 33, -4],
    [-4, 36, 36, -4],
    [-4, 33, 39, -4],
    [-4, 30, 42, -4],
    [-4, 29, 44, -5],
    [-4, 28, 46, -6],
    [-3, 24, 49, -6],
    [-2, 20, 52, -6],
    [-2, 18, 53, -5],
    [-2, 16, 54, -4],
    [-2, 15, 55, -4],
    [-2, 14, 56, -4],
    [-2, 12, 57, -3],
    [-2, 10, 58, -2],
    [-1, 7, 60, -2],
    [0, 4, 62, -2],
    [0, 2, 63, -1],
];
fn soft(phase: i32) -> [i32; 4] {
    let p = phase >> 1;
    [16 - p, 32 - p, 16 + p, p]
}
/// Angular modes of oblong blocks continue past the corner of the longer side.
pub fn widen(mode: i32, lw: usize, lh: usize) -> i32 {
    if lw == lh || !(2..=66).contains(&mode) {
        return mode;
    }
    let ratio = lw.abs_diff(lh) as i32;
    let more = if ratio > 1 { 2 * ratio } else { 0 };
    if lw > lh && mode < 8 + more {
        mode + 65
    } else if lh > lw && mode > 60 - more {
        mode - 67
    } else {
        mode
    }
}
/// How to predict a block from its border.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub w: usize,
    pub h: usize,
    /// Mode after `widen`.
    pub mode: i32,
    pub luma: bool,
    /// Part of a coding unit that is predicted in stripes.
    pub part: bool,
    /// The residual is accumulated along the prediction direction.
    pub delta: bool,
    pub depth: usize,
}
#[inline(always)]
fn corner_weight(i: usize, scale: usize) -> i32 {
    let n = (i << 1) >> scale;
    if n > 5 { 0 } else { 32 >> n }
}
pub fn predict(b: &mut Border, s: &Shape, out: &mut [u16], stride: usize) {
    let (w, h) = (s.w, s.h);
    let (lw, lh) = (w.ilog2() as usize, h.ilog2() as usize);
    let whole = matches!(
        s.mode,
        0 | -14 | -12 | -10 | -6 | 2 | 34 | 66 | 72 | 76 | 78 | 80
    );
    if whole && b.line == 0 && w * h > 32 && s.luma && !s.part {
        let (a, c) = (b.left[1], b.top[1]);
        smooth(&mut b.left, 2 * h, c);
        smooth(&mut b.top, 2 * w, a)
    }
    let near = w >= 4 && h >= 4 && b.line == 0 && !s.delta;
    match s.mode {
        PLANAR | DC => {
            if s.mode == PLANAR {
                planar(b, (w, h), out, stride)
            } else {
                average(b, (w, h), out, stride)
            }
            if near {
                bend(b, (w, h), (lw + lh - 2) >> 2, out, stride)
            }
        }
        _ => {
            let across = s.mode < 34;
            let turn = match s.mode {
                ..0 => 16 - s.mode,
                0..34 => 18 - s.mode,
                _ => s.mode - 50,
            };
            let least = [24, 14, 2, 0, 0][((lw + lh) >> 1).clamp(2, 6) - 2];
            let far = (s.mode - DOWN).abs().min((s.mode - ACROSS).abs());
            let soft = !whole && b.line == 0 && !s.part && far > least;
            let a = Angular {
                turn,
                soft,
                luma: s.luma,
                near,
                top: (1 << s.depth) - 1,
                line: b.line,
            };
            if across {
                // Predict the mirrored block and turn it.
                let mut t = [0u16; 64 * 64];
                angular(&b.left, &b.top, (h, w), a, &mut t, h);
                for (y, row) in out.chunks_mut(stride).take(h).enumerate() {
                    for (x, v) in row[..w].iter_mut().enumerate() {
                        *v = t[x * h + y]
                    }
                }
            } else {
                angular(&b.top, &b.left, (w, h), a, out, stride)
            }
        }
    }
}
#[derive(Clone, Copy)]
struct Angular {
    turn: i32,
    soft: bool,
    luma: bool,
    near: bool,
    top: i32,
    line: usize,
}
wide! {
    fn planar(b: &Border, size: (usize, usize), out: &mut [u16], stride: usize) {
        let (w, h) = size;
        let (lw, lh) = (w.ilog2(), h.ilog2());
        let (right, below) = (b.top[w + 1] as i32, b.left[h + 1] as i32);
        let round = (w * h) as i32;
        for (y, row) in out.chunks_mut(stride).take(h).enumerate() {
            let left = b.left[y + 1] as i32;
            let (a, c) = ((h - 1 - y) as i32, (y as i32 + 1) * below);
            for (x, (v, &t)) in row[..w].iter_mut().zip(&b.top[1..]).enumerate() {
                let down = (a * t as i32 + c) << lw;
                let along = ((w - 1 - x) as i32 * left + (x as i32 + 1) * right) << lh;
                *v = ((down + along + round) >> (lw + lh + 1)) as u16
            }
        }
    }
}
fn average(b: &Border, (w, h): (usize, usize), out: &mut [u16], stride: usize) {
    let sum = |row: &[u16; LONG], n: usize| {
        let row = &row[1 + b.line..][..n];
        row.iter().map(|&v| v as u32).sum::<u32>()
    };
    let (mut total, mut n) = (0, 0);
    if w >= h {
        total += sum(&b.top, w);
        n += w as u32
    }
    if h >= w {
        total += sum(&b.left, h);
        n += h as u32
    }
    let v = ((total + (n >> 1)) >> n.ilog2()) as u16;
    for row in out.chunks_mut(stride).take(h) {
        row[..w].fill(v)
    }
}
wide! {
    /// Blend samples near the edges with their neighbours.
    fn bend(b: &Border, size: (usize, usize), scale: usize, out: &mut [u16], stride: usize) {
        let (w, h) = size;
        let mut across = [0i32; 64];
        for (x, v) in across[..w].iter_mut().enumerate() {
            *v = corner_weight(x, scale)
        }
        for (y, row) in out.chunks_mut(stride).take(h).enumerate() {
            let down = corner_weight(y, scale);
            let left = b.left[y + 1] as i32;
            for ((v, &t), &a) in row[..w].iter_mut().zip(&b.top[1..]).zip(&across) {
                let sum = left * a + t as i32 * down + (64 - a - down) * *v as i32;
                *v = ((sum + 32) >> 6) as u16
            }
        }
    }
}
wide! {
    fn angular(
        main: &[u16; LONG],
        side: &[u16; LONG],
        size: (usize, usize),
        a: Angular,
        out: &mut [u16],
        stride: usize,
    ) {
        let (w, h) = size;
        let angle = ANGLES[a.turn.unsigned_abs() as usize] * a.turn.signum();
        let inverse = if angle == 0 {
            0
        } else {
            // Rounded to the nearest.
            (2 * 512 * 32 + angle.abs()) / (2 * angle.abs()) * angle.signum()
        };
        // Samples before the corner come from the other side.
        let mut long = [0u16; 64 + LONG + 80];
        let zero = 64;
        long[zero..zero + LONG].copy_from_slice(main);
        if angle < 0 {
            for x in 1..=h {
                let i = ((x as i32 * -inverse + 256) >> 9).min(h as i32);
                long[zero - x] = side[i as usize]
            }
        }
        for (y, row) in out.chunks_mut(stride).take(h).enumerate() {
            let row = &mut row[..w];
            let at = (y + 1 + a.line) as i32 * angle;
            let (whole, phase) = ((at >> 5) + a.line as i32, at & 31);
            let r = &long[(zero as i32 + whole) as usize..][..w + 4];
            if phase == 0 && !a.soft {
                row.copy_from_slice(&r[1..w + 1])
            } else if a.luma {
                let f = if a.soft { soft(phase) } else { SHARP[phase as usize] };
                let (r0, r1, r2, r3) = (&r[..w], &r[1..w + 1], &r[2..w + 2], &r[3..w + 3]);
                for x in 0..w {
                    let sum = f[0] * r0[x] as i32
                        + f[1] * r1[x] as i32
                        + f[2] * r2[x] as i32
                        + f[3] * r3[x] as i32;
                    row[x] = ((sum + 32) >> 6).clamp(0, a.top) as u16
                }
            } else {
                let (r1, r2) = (&r[1..w + 1], &r[2..w + 2]);
                for x in 0..w {
                    let sum = (32 - phase) * r1[x] as i32 + phase * r2[x] as i32;
                    row[x] = ((sum + 16) >> 5) as u16
                }
            }
        }
        if !a.near || angle < 0 {
            return;
        }
        let logs = (w.ilog2() as i32, h.ilog2() as i32);
        if angle == 0 {
            let scale = (logs.0 + logs.1 - 2) as usize >> 2;
            let corner = side[0] as i32;
            for (y, row) in out.chunks_mut(stride).take(h).enumerate() {
                let slope = side[y + 1] as i32 - corner;
                for (x, v) in row[..w.min(3 << scale)].iter_mut().enumerate() {
                    let more = (slope * corner_weight(x, scale) + 32) >> 6;
                    *v = (*v as i32 + more).clamp(0, a.top) as u16
                }
            }
            return;
        }
        let scale = (logs.1 - (3 * inverse - 2).ilog2() as i32 + 8).min(2);
        if scale < 0 {
            return;
        }
        for x in 0..w.min(3 << scale) {
            let f = corner_weight(x, scale as usize);
            let first = (((x as i32 + 1) * inverse + 256) >> 9) as usize + 1;
            for (row, &s) in out.chunks_mut(stride).zip(&side[first..first + h]) {
                row[x] = ((s as i32 * f + (64 - f) * row[x] as i32 + 32) >> 6) as u16
            }
        }
    }
}
/// Matrix based prediction from a few averages of the border.
pub fn matrix(
    b: &Border,
    (w, h): (usize, usize),
    (mode, turned): (usize, bool),
    depth: usize,
    out: &mut [u16],
    stride: usize,
) {
    let class = match (w, h) {
        (4, 4) => 0,
        (4, _) | (_, 4) | (8, 8) => 1,
        _ => 2,
    };
    let few = if class == 0 { 2 } else { 4 };
    let size = if class == 2 { 8 } else { 4 };
    let reduce = |row: &[u16], out: &mut [i32]| {
        let n = row.len() / few;
        for (d, s) in out.iter_mut().zip(row.chunks_exact(n)) {
            let sum: i32 = s.iter().map(|&v| v as i32).sum();
            *d = (sum + (n as i32 >> 1)) >> n.ilog2()
        }
    };
    let mut input = [0; 8];
    let (first, second) = input.split_at_mut(few);
    let (top, left) = (&b.top[1..=w], &b.left[1..=h]);
    reduce(if turned { left } else { top }, first);
    reduce(if turned { top } else { left }, &mut second[..few]);
    let base = input[0];
    let count = 2 * few - (class == 2) as usize;
    if class == 2 {
        for i in 0..7 {
            input[i] = input[i + 1] - base
        }
    } else {
        input[0] = (1 << (depth - 1)) - base;
        for v in &mut input[1..count] {
            *v -= base
        }
    }
    let offset = 32 - 32 * input[..count].iter().sum::<i32>();
    let most = (1 << depth) - 1;
    let mut small = [0i32; 64];
    for (i, d) in small[..size * size].iter_mut().enumerate() {
        let row: &[u8] = match class {
            0 => &MIP_SMALL[mode][i],
            1 => &MIP_MIDDLE[mode][i],
            _ => &MIP_LARGE[mode][i],
        };
        let sum: i32 = row.iter().zip(&input).map(|(&m, &v)| m as i32 * v).sum();
        *d = (((sum + offset) >> 6) + base).clamp(0, most)
    }
    if turned {
        for y in 0..size {
            for x in 0..y {
                small.swap(y * size + x, x * size + y)
            }
        }
    }
    // Lines between known samples, first across and then down.
    let (across, down) = (w / size, h / size);
    for y in 0..size {
        let line = (y + 1) * down - 1;
        let mut before = b.left[line + 1] as i32;
        for x in 0..size {
            let v = small[y * size + x];
            for i in 1..=across {
                let sum = (across - i) as i32 * before + i as i32 * v;
                out[line * stride + x * across + i - 1] =
                    ((sum + across as i32 / 2) >> across.ilog2()) as u16
            }
            before = v
        }
    }
    if down > 1 {
        for x in 0..w {
            let mut before = b.top[x + 1] as i32;
            for y in 0..size {
                let v = out[((y + 1) * down - 1) * stride + x] as i32;
                for i in 1..down {
                    let sum = (down - i) as i32 * before + i as i32 * v;
                    out[(y * down + i - 1) * stride + x] =
                        ((sum + down as i32 / 2) >> down.ilog2()) as u16
                }
                before = v
            }
        }
    }
}
/// Line through pairs of luma and chroma samples: slope, shift and offset.
/// There are two or four pairs.
pub fn fit(pairs: &[[i32; 2]]) -> [i32; 3] {
    let mut p = [[0; 2]; 4];
    match *pairs {
        [a, b] => p = [b, a, b, a],
        [a, b, c, d] => p = [a, b, c, d],
        _ => (),
    }
    let (mut low, mut high) = ([0, 2], [1, 3]);
    if p[low[0]][0] > p[low[1]][0] {
        low.swap(0, 1)
    }
    if p[high[0]][0] > p[high[1]][0] {
        high.swap(0, 1)
    }
    if p[low[0]][0] > p[high[1]][0] {
        std::mem::swap(&mut low, &mut high)
    }
    if p[low[1]][0] > p[high[0]][0] {
        std::mem::swap(&mut low[1], &mut high[0])
    }
    let mean = |i: [usize; 2], k: usize| (p[i[0]][k] + p[i[1]][k] + 1) >> 1;
    let (dark, bright) = (mean(low, 0), mean(high, 0));
    let (first, last) = (mean(low, 1), mean(high, 1));
    let diff = bright - dark;
    if diff <= 0 {
        return [0, 0, first];
    }
    const DIVIDE: [i32; 16] = [0, 7, 6, 5, 5, 4, 4, 3, 3, 2, 2, 1, 1, 1, 1, 0];
    let rise = last - first;
    let mut x = diff.ilog2() as i32;
    let part = ((diff << 4) >> x) & 15;
    x += (part != 0) as i32;
    let y = if rise == 0 {
        0
    } else {
        rise.unsigned_abs().ilog2() as i32 + 1
    };
    let half = if y > 0 { 1 << (y - 1) } else { 0 };
    let mut a = (rise * (DIVIDE[part as usize] | 8) + half) >> y;
    let k = (3 + x - y).max(1);
    if 3 + x - y < 1 {
        a = a.signum() * 15
    }
    [a, k, first - ((a * dark) >> k)]
}
/// Mode of chroma blocks with twice the vertical resolution.
pub const STRETCHED: [u8; 67] = [
    0, 1, 61, 62, 63, 64, 65, 66, 2, 3, 5, 6, 8, 10, 12, 13, 14, 16, 18, 20, 22, 23, 24, 26, 28,
    30, 31, 33, 34, 35, 36, 37, 38, 39, 40, 41, 41, 42, 43, 43, 44, 44, 45, 45, 46, 47, 48, 48, 49,
    49, 50, 51, 51, 52, 52, 53, 54, 55, 55, 56, 56, 57, 57, 58, 59, 59, 60,
];
/// Most probable luma modes from those on the left and above.
pub fn probable(a: i32, b: i32) -> [i32; 5] {
    let around = |v: i32, by: i32| 2 + (v + by).rem_euclid(64);
    let (low, high) = (a.min(b), a.max(b));
    if high <= DC {
        [DC, DOWN, ACROSS, 46, 54]
    } else if a == b || low <= DC {
        [
            high,
            around(high, 61),
            around(high, -1),
            around(high, 60),
            around(high, 0),
        ]
    } else {
        let [c, d, e] = match high - low {
            1 => [around(low, 61), around(high, -1), around(low, 60)],
            62.. => [around(low, -1), around(high, 61), around(low, 0)],
            2 => [around(low, -1), around(low, 61), around(high, -1)],
            _ => [around(low, 61), around(low, -1), around(high, 61)],
        };
        [a, b, c, d, e]
    }
}
#[test]
fn modes_keep_their_angles() {
    assert_eq!(widen(2, 3, 2), 67);
    assert_eq!(widen(66, 2, 6), -1);
    assert_eq!(widen(34, 2, 6), 34);
    assert_eq!(probable(0, 1), [1, 50, 18, 46, 54]);
    assert_eq!(probable(66, 66), [66, 65, 3, 64, 4]);
}
#[test]
fn flat_borders_stay_flat() {
    for mode in 0..=66 {
        for (w, h) in [(4, 4), (16, 8), (8, 64), (64, 64)] {
            for luma in [false, true] {
                let mut b = Border {
                    left: [700; LONG],
                    top: [700; LONG],
                    line: 0,
                };
                let s = Shape {
                    w,
                    h,
                    mode: widen(mode, w.ilog2() as usize, h.ilog2() as usize),
                    luma,
                    part: false,
                    delta: false,
                    depth: 10,
                };
                let mut out = [0; 4096];
                predict(&mut b, &s, &mut out, 64);
                assert!(
                    (0..h).all(|y| out[y * 64..][..w].iter().all(|&v| v == 700)),
                    "{s:?} {out:?}"
                );
            }
        }
    }
}
