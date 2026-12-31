//! The other kind of intra pictures in Windows Media Video 8, whose blocks are
//! predicted from the pixels around them.
use super::{tables::*, *};

/// Edge pixels in one line: the second column to the left and the first one
/// from below to above, the corner, sixteen above and eight in the row above
/// those.
type Edge = [u8; 41];
const LEFT: usize = 8;
const CORNER: usize = 16;
const ABOVE: usize = 17;
const HIGH: usize = 33;

/// Extra bits, whether they belong to the run, and the least run and level.
const LONG: [(u8, bool, u8, u8); 27] = [
    (3, true, 16, 0),
    (3, true, 24, 0),
    (2, true, 4, 1),
    (3, true, 8, 1),
    (5, true, 32, 0),
    (4, true, 16, 1),
    (2, false, 0, 4),
    (2, false, 0, 8),
    (2, false, 0, 12),
    (3, false, 0, 16),
    (3, false, 0, 24),
    (2, false, 1, 3),
    (3, false, 1, 7),
    (2, true, 16, 0),
    (2, true, 20, 0),
    (2, true, 24, 0),
    (2, true, 28, 0),
    (4, true, 32, 0),
    (4, true, 48, 0),
    (2, true, 4, 1),
    (3, true, 8, 1),
    (4, true, 16, 1),
    (2, false, 0, 4),
    (3, false, 0, 8),
    (4, false, 0, 16),
    (2, false, 1, 3),
    (3, false, 1, 7),
];
/// Pairs of a run and a level.
const PAIRS: [(u8, u8); 32] = [
    (2, 2),
    (3, 2),
    (3, 3),
    (5, 3),
    (2, 3),
    (4, 2),
    (4, 3),
    (6, 3),
    (2, 4),
    (5, 2),
    (3, 4),
    (7, 3),
    (2, 5),
    (6, 2),
    (4, 4),
    (8, 3),
    (2, 6),
    (7, 2),
    (3, 5),
    (5, 4),
    (2, 7),
    (8, 2),
    (4, 5),
    (6, 4),
    (2, 8),
    (9, 2),
    (3, 6),
    (7, 4),
    (2, 9),
    (10, 2),
    (4, 6),
    (8, 4),
];
const LEAST: [i32; 17] = [0, 1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193];
/// Weights in 256ths by position in the scan.
const MATRIX: [i32; 64] = [
    256, 256, 256, 256, 256, 256, 259, 262, 265, 269, 272, 275, 278, 282, 285, 288, 292, 295, 299,
    303, 306, 310, 314, 317, 321, 325, 329, 333, 337, 341, 345, 349, 353, 358, 362, 366, 371, 375,
    379, 384, 389, 393, 398, 403, 408, 413, 417, 422, 428, 433, 438, 443, 448, 454, 459, 465, 470,
    476, 482, 488, 493, 499, 505, 511,
];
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
/// Directions by what the blocks around use and by the code.
const TURNS: [[u8; 12]; 3] = [
    [0, 8, 4, 10, 11, 2, 6, 9, 1, 3, 5, 7],
    [4, 0, 8, 11, 10, 3, 5, 2, 6, 9, 1, 7],
    [8, 0, 4, 10, 11, 1, 7, 2, 6, 9, 3, 5],
];

/// The state of one picture.
struct Picture {
    quant: i32,
    chroma_quant: i32,
    matrix: bool,
    // Books are chosen when they are needed first.
    runs: [Option<usize>; 4],
    dcs: [Option<usize>; 3],
    turns: Option<usize>,
    /// Number of coefficients and direction of the blocks in two rows.
    near: Vec<[(usize, u8); 2]>,
}
/// How to predict one block.
struct Plan {
    turn: usize,
    /// The code of the direction.
    raw: usize,
    /// A value for all pixels.
    flat: Option<i32>,
    count: usize,
}
impl Picture {
    fn dc(&mut self, b: &mut Bits, mode: usize) -> Option<(i32, bool)> {
        let book = match self.dcs[mode] {
            Some(n) => n,
            None => *self.dcs[mode].insert(b.get(3)? + 8 * usize::from(self.quant < 13)),
        };
        let v = X8_DC[book].read(b)?;
        let (i, last) = (v % 17, v > 16);
        if i == 0 {
            return Some((0, last));
        }
        let n = i.div_ceil(2);
        let more = b.get(n - usize::from(n > 1))? as i32;
        let level = LEAST[i] + (more >> 1);
        Some((if more & 1 != 0 { -level } else { level }, last))
    }
    fn choose(&mut self, b: &mut Bits, mode: usize) -> Option<usize> {
        if self.runs[mode].is_none() {
            let base = 16 * usize::from(self.quant < 13) + 8 * (mode >> 1);
            self.runs[mode] = Some(base + b.get(3)?)
        }
        self.runs[mode]
    }
    /// Run, level less one and whether it is the last.
    fn run(&mut self, b: &mut Bits, book: usize) -> Option<(usize, i32, bool)> {
        let i = X8_RUNS[book].read(b)?;
        Some(match i {
            ..46 => {
                let last = i > 22;
                let i = i % 23;
                let (run, level) = match i {
                    ..16 => (i, 0),
                    16..20 => (i - 16, 1),
                    20..22 => (i - 20, 2),
                    _ => (0, 3),
                };
                (run, level, last)
            }
            46..73 => {
                let (n, runs, run, level) = LONG[i - 46];
                let more = b.get(n as usize)?;
                let (run, level) = (run as usize, level as i32);
                if runs {
                    (run + more, level, i > 58)
                } else {
                    (run, level + more as i32, i > 58)
                }
            }
            73 | 74 => {
                let (run, level) = PAIRS[b.get(5)?];
                (run as usize, level as i32, i == 74)
            }
            _ => {
                let level = b.get(if i == 75 { 4 } else { 7 })? as i32;
                (b.get(6)?, level, b.flag()?)
            }
        })
    }
    /// What to expect from the blocks around: direction and coefficients.
    fn expect(&self, x: usize, y: usize) -> (usize, usize) {
        let odd = y & 1;
        let above = |x: usize| self.near[x][1 - odd];
        match (x, y) {
            (0, 0) => return (0, 16),
            (0, _) => return (1, above(0).0),
            (_, 0) => return (2, self.near[x - 1][0].0),
            _ => (),
        }
        let (b, a, c) = (above(x), self.near[x - 1][odd], above(x - 1));
        let mut count = (b.0, b.1).min(a);
        if x & y != 0 {
            count = count.min(c)
        }
        let turn = match (a.1, b.1) {
            (0, 0) | (0, 2) | (1, 0) => 0,
            (0, 1) | (1, 1) => 1,
            (2, _) => 2,
            _ => match (self.quant > 12, c.1) {
                (true, _) => 2,
                (false, 0) => 0,
                (false, 1) => 2,
                _ => 1,
            },
        };
        (turn, count.0)
    }
}

impl Decoder {
    /// The picture after its header.
    pub fn other_intra(&mut self, b: &mut Bits) -> Option<()> {
        let [mw, mh] = self.count;
        let quant = self.head.quant;
        let mut p = Picture {
            quant,
            chroma_quant: if quant < 5 {
                quant
            } else {
                quant + ((quant + 3) >> 3)
            },
            matrix: b.flag()?,
            runs: [None; 4],
            dcs: [None; 3],
            turns: None,
            near: vec![[(0, 0); 2]; 2 * mw],
        };
        for y in 0..2 * mh {
            (b.pos < b.data.len() * 8).then_some(())?;
            for x in 0..2 * mw {
                let edges = [x == 0, y == 0, x + 1 == 2 * mw];
                let (turn, count) = p.expect(x, y);
                self.x8_block(b, &mut p, 0, [x, y], (turn, count), edges)?;
                if x & y & 1 == 0 {
                    continue;
                }
                let [cx, cy] = [x / 2, y / 2];
                let edges = [cx == 0, cy == 0, x + 1 == 2 * mw];
                let turn = match edges {
                    [false, false, _] => p.near[x - 1][0].1 as usize * 4,
                    [_, true, _] => 8,
                    _ => 4,
                };
                for k in 1..3 {
                    self.x8_block(b, &mut p, k, [cx, cy], (turn, 0), edges)?
                }
                let i = cy * mw + cx;
                self.done[i] = true;
                self.quants[i] = quant as u8;
                self.now.kinds[i] = INTRA
            }
        }
        self.now.vectors.fill([0; 2]);
        Some(())
    }
    fn x8_block(
        &mut self,
        b: &mut Bits,
        p: &mut Picture,
        k: usize,
        [x, y]: [usize; 2],
        (turn, count): (usize, usize),
        edges: [bool; 3],
    ) -> Option<()> {
        let stride = self.now.stride(k);
        let at = 8 * (y * stride + x);
        let quant = if k == 0 { p.quant } else { p.chroma_quant };
        let (edge, range, sum) = collect(&self.now.planes[k], stride, at, edges);
        let mut plan = Plan {
            turn,
            raw: 0,
            flat: (range < 3).then_some(((sum + 9) * 6899) >> 17),
            count,
        };
        if range < quant || range < 3 {
            plan.turn = 0
        }
        if k == 0 {
            if range < 2 * quant {
                plan.turn = match (edges[0] || edges[1], plan.turn) {
                    (false, 1) => 11,
                    (false, 2) => 10,
                    _ => 0,
                }
            } else {
                let book = match p.turns {
                    Some(n) => n,
                    None if quant < 13 => *p.turns.insert(2 + b.get(2)?),
                    None => *p.turns.insert(b.get(1)?),
                };
                plan.raw = X8_TURN[book].read(b)?;
                plan.turn = TURNS[plan.turn][plan.raw] as usize
            }
        }
        let c = &mut self.blocks[0];
        c.fill(0);
        let (n, dc) = coefficients(b, p, k, &plan, c)?;
        let out = &mut self.now.planes[k][at..];
        let still = n == 0 && dc == 0;
        let small = dc.abs() < 2;
        match plan.flat {
            Some(v) if n == 0 && small => {
                // The value is rounded in a way of its own.
                let part = ((1 << 16) + (quant >> 1)) / quant;
                let dc = dc + ((v * part + (1 << 12)) >> 13);
                fill(out, stride, (dc * quant + 4) >> 3)
            }
            _ => {
                c[0] = dc * quant;
                if !small && !(edges[0] && edges[1]) {
                    compensate(c, plan.turn)
                }
                match plan.flat {
                    Some(v) => fill(out, stride, v),
                    None => predict(out, stride, &edge, plan.turn),
                }
                if !still {
                    transform::inverse(Transform::Windows, c);
                    add(out, stride, c)
                }
            }
        }
        c.fill(0);
        if k == 0 {
            let turn = match plan.turn {
                4 => 1,
                8 => 2,
                _ => 0,
            };
            p.near[x][y & 1] = (n, turn)
        }
        if self.modes.filter {
            let plane = &mut self.now.planes[k];
            // A value that ends up flat still counts as one with a residual.
            let still = still && !(plan.flat.is_some() && small);
            if !(edges[1] || still && matches!(plan.turn, 0 | 4)) {
                smooth(plane, at, stride, 1, p.quant)
            }
            if !(edges[0] || still && matches!(plan.turn, 0 | 8)) {
                smooth(plane, at, 1, stride, p.quant)
            }
        }
        Some(())
    }
}

/// Edge pixels, their range and their sum.
fn collect(plane: &[u8], stride: usize, at: usize, edges: [bool; 3]) -> (Edge, i32, i32) {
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
        e[CORNER] = plane[at - stride - 1];
        sum += e[CORNER] as i32
    }
    sum += e[ABOVE + 8] as i32 + e[ABOVE + 9] as i32;
    (e, range, sum)
}
/// Read a block. Returns the number of coefficients and the DC level.
fn coefficients(
    b: &mut Bits,
    p: &mut Picture,
    k: usize,
    plan: &Plan,
    c: &mut Block,
) -> Option<(usize, i32)> {
    let mode = if k > 0 {
        2
    } else {
        usize::from(plan.count > 0)
    };
    let (dc, last) = p.dc(b, mode)?;
    if last {
        return Some((0, dc));
    }
    let matrix = p.matrix && (k > 0 || plan.raw > 2);
    let mut most = 64;
    let mode = match (k, plan.raw, plan.count) {
        (1.., ..) => 1,
        (_, 5.., _) => 0,
        (.., 2..) => {
            most = plan.count;
            2
        }
        _ => 3,
    };
    let mut book = p.choose(b, mode)?;
    let scan = match plan.turn {
        1 | 7 | 8 | 11 => 2,
        3 | 4 | 5 | 10 => 1,
        _ => 0,
    };
    let scan = [&WMV_INTER, &WMV_FROM_ABOVE, &WMV_FROM_LEFT][scan];
    let (mut n, mut at) = (0, 0);
    loop {
        n += 1;
        if n >= most {
            book = p.choose(b, 3)?
        }
        let (run, level, last) = p.run(b, book)?;
        at += run + 1;
        if at > 63 {
            return None;
        }
        let v = (level + 1) * 2 * p.quant + ((p.quant - 1) | 1);
        let v = if b.flag()? { -v } else { v };
        c[scan[at] as usize] = if matrix { (v * MATRIX[at]) >> 8 } else { v };
        if last {
            return Some((n, dc));
        }
    }
}
/// The prediction already holds a part of the lowest coefficients.
fn compensate(c: &mut Block, turn: usize) {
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
fn fill(out: &mut [u8], stride: usize, v: i32) {
    for row in out.chunks_mut(stride).take(8) {
        row[..8].fill(v.clamp(0, 255) as u8)
    }
}
fn predict(out: &mut [u8], stride: usize, e: &Edge, turn: usize) {
    if turn == 0 {
        return blend(out, stride, e);
    }
    let mean = |a: u8, b: u8| ((a as u16 + b as u16 + 1) >> 1) as u8;
    let mix = |a: u8, b: u8, w: usize| ((a as usize * (8 - w) + b as usize * w + 4) >> 3) as u8;
    for (y, row) in out.chunks_mut(stride).take(8).enumerate() {
        for (x, o) in row[..8].iter_mut().enumerate() {
            *o = match turn {
                1 => e[ABOVE + (2 * y + x + 2).min(15)],
                2 => e[ABOVE + 1 + y + x],
                3 => e[ABOVE + y.div_ceil(2) + x],
                4 => mean(e[ABOVE + x], e[HIGH + x]),
                5 if 2 * x < y => e[LEFT + 9 + 2 * x - y],
                5 => e[ABOVE + x - y.div_ceil(2)],
                6 => e[CORNER + x - y],
                7 if x > 2 * y => mean(e[CORNER - 1 + x - 2 * y], e[CORNER + x - 2 * y]),
                7 => e[LEFT + 8 - y + x / 2],
                8 => mean(e[7 - y], e[LEFT + 7 - y]),
                9 => e[LEFT + 6 - (x + y).min(6)],
                10 => mix(e[LEFT + 7 - y], e[ABOVE + x], x),
                _ => mix(e[ABOVE + x], e[LEFT + 7 - y], y),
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
/// Smooth the edge in front of `at`, with `s` from pixel to pixel across it.
fn smooth(plane: &mut [u8], at: usize, s: usize, along: usize, quant: i32) {
    let limit = (quant + 10) >> 3;
    for i in 0..8 {
        let at = at + i * along;
        if at < 5 * s {
            continue;
        }
        let p: [i32; 10] = std::array::from_fn(|k| plane[at + k * s - 5 * s] as i32);
        let near = |k: usize| i32::from((p[k] - p[k + 1]).abs() <= limit);
        let own: i32 = (1..5).map(near).sum();
        if own > 0 && own + near(0) + (5..9).map(near).sum::<i32>() >= 6 {
            let inside = &p[1..9];
            if inside.iter().max() < inside.iter().min().map(|v| v + 2 * quant).as_ref() {
                let v = [
                    4 * p[2] + 3 * p[3] + p[7],
                    3 * p[2] + 3 * p[4] + 2 * p[7],
                    2 * p[2] + 3 * p[5] + 3 * p[7],
                    p[2] + 3 * p[6] + 4 * p[7],
                ];
                for (k, v) in v.into_iter().enumerate() {
                    plane[at + k * s - 2 * s] = ((v + 4) >> 3) as u8
                }
                continue;
            }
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
