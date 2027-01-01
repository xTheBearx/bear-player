//! Collect and extend edge pixels for directional WMV8 predictions.
use crate::mpeg4::texture::Block;

/// Edge pixels in one line: the second column to the left and the first one
/// from below to above, the corner, sixteen above and eight in the row above
/// those.
pub(super) type Edge = [u8; 41];
const LEFT: usize = 8;
const CORNER: usize = 16;
const ABOVE: usize = 17;
const HIGH: usize = 33;

/// How much the pixels above and to the left count.
const WEIGHTS: [[(u16, u16); 8]; 8] = [
    [
        (640, 640),
        (669, 480),
        (708, 354),
        (748, 257),
        (792, 198),
        (760, 143),
        (808, 101),
        (772, 72),
    ],
    [
        (480, 669),
        (537, 537),
        (598, 416),
        (661, 316),
        (719, 250),
        (707, 185),
        (768, 134),
        (745, 97),
    ],
    [
        (354, 708),
        (416, 598),
        (488, 488),
        (564, 388),
        (634, 317),
        (642, 241),
        (716, 179),
        (706, 132),
    ],
    [
        (257, 748),
        (316, 661),
        (388, 564),
        (469, 469),
        (543, 395),
        (571, 311),
        (655, 238),
        (660, 180),
    ],
    [
        (198, 792),
        (250, 719),
        (317, 634),
        (395, 543),
        (469, 469),
        (507, 380),
        (597, 299),
        (616, 231),
    ],
    [
        (161, 855),
        (206, 788),
        (266, 710),
        (340, 623),
        (411, 548),
        (455, 455),
        (548, 366),
        (576, 288),
    ],
    [
        (122, 972),
        (159, 914),
        (211, 842),
        (276, 758),
        (341, 682),
        (389, 584),
        (483, 483),
        (520, 390),
    ],
    [
        (110, 1172),
        (144, 1107),
        (193, 1028),
        (254, 932),
        (317, 846),
        (366, 731),
        (458, 611),
        (499, 499),
    ],
];

/// Edge pixels, their range and their sum.
pub(super) fn collect(
    plane: &[u8],
    stride: usize,
    at: usize,
    edges: [bool; 3],
) -> (Edge, i32, i32) {
    let mut e = [0x80; 41];
    let [left, top, right] = edges;
    if left && top {
        return (e, 0, 0x80 * 19);
    }
    if !left {
        for i in 0..8 {
            let r = &plane[at + (7 - i) * stride - 2..];
            e[i] = r[0];
            e[LEFT + i] = r[1]
        }
    }
    if !top {
        let row = &plane[at - stride..];
        e[ABOVE..ABOVE + 8].copy_from_slice(&row[..8]);
        if right {
            e[ABOVE + 8..HIGH].fill(row[7])
        } else {
            e[ABOVE + 8..HIGH].copy_from_slice(&row[8..16])
        }
        e[HIGH..].copy_from_slice(&plane[at - 2 * stride..][..8])
    }
    extend(e, [left, top], || plane[at - stride - 1])
}

fn extend(mut e: Edge, [left, top]: [bool; 2], corner: impl FnOnce() -> u8) -> (Edge, i32, i32) {
    let used = match (left, top) {
        (false, false) => [LEFT..CORNER, ABOVE..ABOVE + 8],
        (true, _) => [0..0, ABOVE..ABOVE + 8],
        _ => [LEFT..CORNER, 0..0],
    };
    let list = || used.iter().flat_map(|r| &e[r.clone()]).map(|&v| v as i32);
    let mut sum: i32 = list().sum();
    let range = list().max().unwrap_or(0) - list().min().unwrap_or(0);
    if left || top {
        let mean = (sum + 4) >> 3;
        if left {
            e[..ABOVE].fill(mean as u8)
        } else {
            e[CORNER..].fill(mean as u8)
        }
        sum += 9 * mean
    } else {
        e[CORNER] = corner();
        sum += e[CORNER] as i32
    }
    sum += e[ABOVE + 8] as i32 + e[ABOVE + 9] as i32;
    (e, range, sum)
}
/// The prediction already holds a part of the lowest coefficients.
pub(super) fn compensate(c: &mut Block, turn: usize) {
    let dc = c[0];
    let part = |f: i32| (f * dc + 0x8000) >> 16;
    match turn {
        1 | 2 => (),
        0 | 5 | 6 | 7 => {
            let mut both = |x: usize, y: usize, v: i32| {
                c[8 * y + x] += v;
                if x != y {
                    c[8 * x + y] += v
                }
            };
            for (i, f) in [3811, 487, 506, 135, 173, 61, 42].into_iter().enumerate() {
                both(i + 1, 0, -part(f))
            }
            both(2, 1, part(135));
            both(3, 1, part(135));
            both(5, 1, part(61));
            both(4, 1, part(42));
            both(4, 4, part(42));
            both(1, 1, part(1084))
        }
        _ => {
            let step = if matches!(turn, 3 | 4 | 11) { 8 } else { 1 };
            for (i, f) in [(1, 6269), (3, 708), (5, 172), (7, 73)] {
                c[step * i] -= part(f)
            }
        }
    }
}
pub(super) fn fill(out: &mut [u8], stride: usize, v: i32) {
    for row in out.chunks_mut(stride).take(8) {
        row[..8].fill(v.clamp(0, 255) as u8)
    }
}

fn mean(a: u8, b: u8) -> u8 {
    ((a as u16 + b as u16 + 1) >> 1) as u8
}
fn horizontal(e: &Edge, turn: usize, x: usize, y: usize) -> u8 {
    let mix = |a: u8, b: u8, w: usize| ((a as usize * (8 - w) + b as usize * w + 4) >> 3) as u8;

    match turn {
        6 => e[CORNER + x - y],
        7 if x > 2 * y => mean(e[CORNER - 1 + x - 2 * y], e[CORNER + x - 2 * y]),
        7 => e[LEFT + 8 - y + x / 2],
        8 => mean(e[7 - y], e[LEFT + 7 - y]),
        9 => e[LEFT + 6 - (x + y).min(6)],
        10 => mix(e[LEFT + 7 - y], e[ABOVE + x], x),
        _ => mix(e[ABOVE + x], e[LEFT + 7 - y], y),
    }
}
pub(super) fn predict(out: &mut [u8], stride: usize, e: &Edge, turn: usize) {
    if turn == 0 {
        return blend(out, stride, e);
    }
    for (y, row) in out.chunks_mut(stride).take(8).enumerate() {
        for (x, o) in row[..8].iter_mut().enumerate() {
            *o = match turn {
                1 => e[ABOVE + (2 * y + x + 2).min(15)],
                2 => e[ABOVE + 1 + y + x],
                3 => e[ABOVE + y.div_ceil(2) + x],
                4 => mean(e[ABOVE + x], e[HIGH + x]),
                5 if 2 * x < y => e[LEFT + 9 + 2 * x - y],
                5 => e[ABOVE + x - y.div_ceil(2)],
                _ => horizontal(e, turn, x, y),
            }
        }
    }
}
/// A smooth surface from all edges, whose pixels count less with distance.
fn blend(out: &mut [u8], stride: usize, e: &Edge) {
    let gather = |pixel: &dyn Fn(usize) -> u8, n: usize| {
        std::array::from_fn::<u32, 8, _>(|j| {
            let mut sum = [0u16; 2];
            for i in 0..n {
                // Those beyond the block reach the last places only.
                if i >= 10 && j < 7 || i >= 8 && j < 5 {
                    continue;
                }
                let d = i.abs_diff(j);
                sum[d & 1] = sum[d & 1].wrapping_add((pixel(i) as u16) << 4 >> (d >> 1))
            }
            sum[0].wrapping_add(((sum[1] as u32 * 181 + 128) >> 8) as u16) as u32
        })
    };
    let left = gather(&|i| e[LEFT + 7 - i], 8);
    let above = gather(&|i| e[ABOVE + i], 12);
    for ((row, l), w) in out.chunks_mut(stride).zip(left).zip(&WEIGHTS) {
        for ((o, a), &(u, v)) in row.iter_mut().zip(above).zip(w) {
            *o = ((a * u as u32 + l * v as u32 + 0x8000) >> 16) as u8
        }
    }
}

fn soft_edge(p: &[i32; 10], quant: i32) -> Option<[i32; 4]> {
    let limit = (quant + 10) >> 3;
    let near = |k: usize| i32::from((p[k] - p[k + 1]).abs() <= limit);
    let own: i32 = (1..5).map(near).sum();
    if own > 0 && own + near(0) + (5..9).map(near).sum::<i32>() >= 6 {
        let inside = &p[1..9];
        if inside.iter().max() < inside.iter().min().map(|v| v + 2 * quant).as_ref() {
            return Some([
                4 * p[2] + 3 * p[3] + p[7],
                3 * p[2] + 3 * p[4] + 2 * p[7],
                2 * p[2] + 3 * p[5] + 3 * p[7],
                p[2] + 3 * p[6] + 4 * p[7],
            ]);
        }
    }
    None
}
/// Smooth the edge in front of `at`, with `s` from pixel to pixel across it.
pub(super) fn smooth(plane: &mut [u8], at: usize, [s, along]: [usize; 2], quant: i32) {
    for i in 0..8 {
        let at = at + i * along;
        if at < 5 * s {
            continue;
        }
        let p: [i32; 10] = std::array::from_fn(|k| plane[at + k * s - 5 * s] as i32);

        if let Some(v) = soft_edge(&p, quant) {
            for (k, v) in v.into_iter().enumerate() {
                plane[at + k * s - 2 * s] = ((v + 4) >> 3) as u8
            }
            continue;
        }
        let slope = |k: usize| (2 * p[k] - 5 * p[k + 1] + 5 * p[k + 2] - 2 * p[k + 3] + 4) >> 3;
        let own = slope(3);
        if own.abs() >= quant {
            continue;
        }
        let more = own.abs() - slope(1).abs().min(slope(5).abs());
        let step = p[4] - p[5];
        if more > 0 && (step ^ own) < 0 {
            let v = ((5 * more) >> 3).min(step.abs() >> 1) * step.signum();
            plane[at - s] = (p[4] - v) as u8;
            plane[at] = (p[5] + v) as u8
        }
    }
}

#[test]
fn missing_edges_use_neutral_or_replicated_samples() {
    let (edge, range, sum) = collect(&[], 16, 0, [true, true, false]);
    assert_eq!(edge, [128; 41]);
    assert_eq!((range, sum), (0, 128 * 19));
    let (edge, range, sum) = collect(&[33; 32], 16, 32, [true, false, true]);
    assert_eq!(edge, [33; 41]);
    assert_eq!((range, sum), (0, 33 * 19));
}

#[test]
fn constant_edges_predict_every_direction_and_smoothing_keeps_them_flat() {
    let mut pixels = [51; 16 * 16];
    for turn in 1..12 {
        predict(&mut pixels, 16, &[51; 41], turn);
        assert_eq!(pixels, [51; 16 * 16]);
    }
    smooth(&mut pixels, 8, [1, 16], 8);
    smooth(&mut pixels, 8 * 16, [16, 1], 8);
    assert_eq!(pixels, [51; 16 * 16]);
}
