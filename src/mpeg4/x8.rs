//! The other kind of intra pictures in Windows Media Video 8, whose blocks are
//! predicted from the pixels around them.
use super::{tables::*, *};

mod coefficients;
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
    fn new(quant: i32, matrix: bool, mw: usize) -> Self {
        Self {
            quant,
            chroma_quant: if quant < 5 {
                quant
            } else {
                quant + ((quant + 3) >> 3)
            },
            matrix,
            runs: [None; 4],
            dcs: [None; 3],
            turns: None,
            near: vec![[(0, 0); 2]; 2 * mw],
        }
    }
    fn direction(&self, a: u8, b: u8, c: u8) -> usize {
        match (a, b) {
            (0, 0) | (0, 2) | (1, 0) => 0,
            (0, 1) | (1, 1) => 1,
            (2, _) => 2,
            _ => match (self.quant > 12, c) {
                (true, _) => 2,
                (false, 0) => 0,
                (false, 1) => 2,
                _ => 1,
            },
        }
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

        (self.direction(a.1, b.1, c.1), count.0)
    }
}

struct Site {
    k: usize,
    xy: [usize; 2],
    stride: usize,
    edges: [bool; 3],
    quant: i32,
}

impl Site {
    fn at(&self) -> usize {
        8 * (self.xy[1] * self.stride + self.xy[0])
    }
}
impl Decoder {
    /// The picture after its header.
    pub fn other_intra(&mut self, b: &mut Bits) -> Option<()> {
        let [mw, mh] = self.count;
        let quant = self.head.quant;

        let mut p = Picture::new(quant, b.flag()?, mw);
        for y in 0..2 * mh {
            (b.pos < b.data.len() * 8).then_some(())?;
            for x in 0..2 * mw {
                let site = self.x8_site(0, [x, y], quant);
                let expected = p.expect(x, y);
                self.x8_block(b, &mut p, &site, expected)?;
                if x & y & 1 == 0 {
                    continue;
                }

                self.x8_chroma(b, &mut p, [x, y])?;
            }
        }
        self.now.vectors.fill([0; 2]);
        Some(())
    }

    fn x8_chroma(&mut self, b: &mut Bits, p: &mut Picture, [x, y]: [usize; 2]) -> Option<()> {
        let [cx, cy] = [x / 2, y / 2];
        let turn = match [cx == 0, cy == 0] {
            [false, false] => p.near[x - 1][0].1 as usize * 4,
            [_, true] => 8,
            _ => 4,
        };
        for k in 1..3 {
            let site = self.x8_site(k, [cx, cy], p.chroma_quant);
            self.x8_block(b, p, &site, (turn, 0))?;
        }
        let i = cy * self.count[0] + cx;
        self.done[i] = true;
        self.quants[i] = p.quant as u8;
        self.now.kinds[i] = INTRA;

        Some(())
    }

    fn x8_site(&self, k: usize, [x, y]: [usize; 2], quant: i32) -> Site {
        let width = if k == 0 {
            2 * self.count[0]
        } else {
            self.count[0]
        };
        Site {
            k,
            xy: [x, y],
            stride: self.now.stride(k),
            edges: [x == 0, y == 0, x + 1 == width],
            quant,
        }
    }
    fn x8_block(
        &mut self,
        b: &mut Bits,
        p: &mut Picture,
        site: &Site,
        expected: (usize, usize),
    ) -> Option<()> {
        let k = site.k;
        let (edge, range, sum) = collect(&self.now.planes[k], site.stride, site.at(), site.edges);
        let plan = site.plan(b, p, expected, (range, sum))?;
        let c = &mut self.blocks[0];
        c.fill(0);
        let (n, dc) = p.coefficients(b, k, &plan, c)?;
        let still = self.x8_reconstruct(site, &plan, &edge, (n, dc));
        let [x, y] = site.xy;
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
            plan.smooth_edges(plane, site, p.quant, still);
        }
        Some(())
    }
    fn x8_reconstruct(
        &mut self,
        site: &Site,
        plan: &Plan,
        edge: &Edge,
        (n, dc): (usize, i32),
    ) -> bool {
        let c = &mut self.blocks[0];
        let (quant, stride) = (site.quant, site.stride);
        let out = &mut self.now.planes[site.k][site.at()..];

        if let Some(v) = plan.flat_sample(n, dc, quant) {
            fill(out, stride, v);
            c.fill(0);
            return false;
        }
        let still = n == 0 && dc == 0;
        c[0] = dc * quant;
        if dc.abs() >= 2 && !(site.edges[0] && site.edges[1]) {
            compensate(c, plan.turn)
        }
        plan.predict(out, stride, edge);
        if !still {
            transform::inverse(Transform::Windows, c);
            add(out, stride, c)
        }
        c.fill(0);
        still
    }
}

impl Plan {
    fn predict(&self, out: &mut [u8], stride: usize, edge: &Edge) {
        match self.flat {
            Some(v) => fill(out, stride, v),
            None => predict(out, stride, edge, self.turn),
        }
    }

    fn flat_sample(&self, n: usize, dc: i32, quant: i32) -> Option<i32> {
        let v = self.flat?;
        if n != 0 || dc.abs() >= 2 {
            return None;
        }
        // The value is rounded in a way of its own.
        let part = ((1 << 16) + (quant >> 1)) / quant;
        let dc = dc + ((v * part + (1 << 12)) >> 13);

        Some((dc * quant + 4) >> 3)
    }
}
impl Site {
    fn plan(
        &self,
        b: &mut Bits,
        p: &mut Picture,
        (turn, count): (usize, usize),
        (range, sum): (i32, i32),
    ) -> Option<Plan> {
        let quant = self.quant;

        let mut plan = Plan {
            turn: if range < quant || range < 3 { 0 } else { turn },
            raw: 0,
            flat: (range < 3).then_some(((sum + 9) * 6899) >> 17),
            count,
        };
        if self.k == 0 {
            if range < 2 * quant {
                plan.turn = match (self.edges[0] || self.edges[1], plan.turn) {
                    (false, 1) => 11,
                    (false, 2) => 10,
                    _ => 0,
                }
            } else {
                plan.raw = p.raw_turn(b)?;
                plan.turn = TURNS[plan.turn][plan.raw] as usize
            }
        }
        Some(plan)
    }
}

impl Picture {
    fn raw_turn(&mut self, b: &mut Bits) -> Option<usize> {
        let book = match self.turns {
            Some(n) => n,
            None if self.quant < 13 => *self.turns.insert(2 + b.get(2)?),
            None => *self.turns.insert(b.get(1)?),
        };

        X8_TURN[book].read(b)
    }
}

#[test]
fn chroma_site_uses_the_half_width_edge_and_plane_scale() {
    let mut d = Decoder::new(Flavour::Microsoft(5));
    d.count = [2, 2];
    let p = Picture::new(16, false, 2);
    assert_eq!(p.chroma_quant, 18);
    assert_eq!(d.x8_site(0, [1, 1], p.quant).edges, [false; 3]);
    assert_eq!(
        d.x8_site(2, [1, 1], p.chroma_quant).edges,
        [false, false, true]
    );
}
