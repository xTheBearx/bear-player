//! The other kind of intra pictures in Windows Media Video 8, whose blocks are
//! predicted from the pixels around them.
use super::{tables::*, *};

mod edges;
use edges::{collect, compensate, fill, predict};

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

        let plan = Plan::read(b, p, k, (turn, count), edges, (range, sum), quant)?;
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
            let still = still && !(plan.flat.is_some() && small);
            plan.smooth_edges(plane, at, stride, edges, p.quant, still);
        }
        Some(())
    }
}

impl Plan {
    fn read(
        b: &mut Bits,
        p: &mut Picture,
        k: usize,
        (turn, count): (usize, usize),
        edges: [bool; 3],
        (range, sum): (i32, i32),
        quant: i32,
    ) -> Option<Self> {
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

        Some(plan)
    }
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
