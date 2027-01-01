// Deblocking filter, ITU-T H.264 section 8.7. It runs once all slices of a
// picture are present, or behind the slices when a job decodes them all.
use super::{
    frame::*,
    header::Header,
    params::Sps,
    sample::Sample,
    slice::{Grid, Rule},
};
use crate::pool::Writer;
use std::ops::Range;
mod pixels;
use pixels::Strengths;

/// The picture being filtered.
pub struct Filter<'a, P: Sample> {
    pub planes: &'a mut [Writer<P>; 3],
    pub motion: &'a Motion,
    pub grid: &'a Grid,
    pub cols: usize,
    pub rows: usize,
    /// Fields of the picture: 1 top, 2 bottom, 3 frame.
    pub side: u8,
    pub mbaff: bool,
    /// Chroma format, or zero when only `luma` is filtered.
    pub format: usize,
    pub luma: usize,
    pub depth: [usize; 2],
}
/// Motion of one 4x4 block with picture codes instead of list positions.
type Cell = ([u32; 2], [Vector; 2]);

struct Block {
    at: usize,
    rule: Rule,
    limit: i16,
    large: bool,
    intra: bool,
    plain: bool,
}

impl<P: Sample> Filter<'_, P> {
    /// Rows of macroblocks that are filtered together.
    fn unit(&self) -> usize {
        if self.side == 3 && !self.mbaff { 1 } else { 2 }
    }
    pub fn run(&mut self) {
        self.units(0..self.rows / self.unit())
    }
    /// Filter some rows, rows of pairs, or rows of one field.
    fn units(&mut self, units: Range<usize>) {
        for u in units {
            for x in 0..self.cols {
                if self.mbaff {
                    self.macroblock(x, u * 2);
                    self.macroblock(x, u * 2 + 1)
                } else if self.side == 3 {
                    self.macroblock(x, u)
                } else {
                    self.macroblock(x, u * 2 + (self.side == 2) as usize)
                }
            }
        }
    }
    fn motion(&self, mb: usize, x: usize, y: usize) -> Cell {
        let m = self.motion;
        let kind = m.kind[mb];
        let lists = &m.lists[m.slice[mb] as usize - 1];
        let b = y / 2 * 2 + x / 2;
        let mut out = ([u32::MAX; 2], [[0; 2]; 2]);
        for l in 0..2 {
            let r = m.refs[l][mb][b];
            if r >= 0 {
                out.0[l] = if self.mbaff && kind & FIELD != 0 {
                    lists[l][r as usize / 2] & !3 | 1 << (r & 1)
                } else {
                    lists[l][r as usize]
                };
                out.1[l] = m.vectors[l][mb][y * 4 + x]
            }
        }
        out
    }
    fn differs(a: &Cell, b: &Cell, limit: i16) -> bool {
        let near = |a: Vector, b: Vector| {
            (a[0] as i32 - b[0] as i32).abs() < 4
                && (a[1] as i32 - b[1] as i32).abs() < limit as i32
        };
        let straight = || near(a.1[0], b.1[0]) && near(a.1[1], b.1[1]);
        let crossed = || near(a.1[0], b.1[1]) && near(a.1[1], b.1[0]);
        if a.0 == b.0 {
            !(straight() || a.0[0] == a.0[1] && crossed())
        } else if a.0[0] == b.0[1] && a.0[1] == b.0[0] {
            !crossed()
        } else {
            true
        }
    }
    /// Filtered with the largest strengths. Concealed macroblocks are too.
    fn solid(&self, mb: usize) -> bool {
        let m = self.motion;
        m.slice[mb] == 0
            || m.kind[mb] & INTRA != 0
            || self.grid.rules[m.slice[mb] as usize - 1].strong
    }
    fn coded(&self, mb: usize, x: usize, y: usize) -> bool {
        self.grid.coded[mb] >> (y * 4 + x) & 1 != 0
    }
    fn block(&self, x: usize, y: usize) -> Option<Block> {
        let w = self.cols;
        let at = y * w + x;
        let m = self.motion;
        if m.slice[at] == 0 {
            return None;
        }
        let rule = self.grid.rules[m.slice[at] as usize - 1];
        if rule.mode == 1 {
            return None;
        }
        let kind = m.kind[at];
        let field = kind & FIELD != 0;
        let limit = if field { 2 } else { 4 };
        let large = kind & LARGE != 0;
        let intra = self.solid(at);
        // Skipped and similar macroblocks have no edges inside.
        let plain = !intra && kind & (SPLIT | FINE) == 0 && self.grid.coded[at] == 0;

        Some(Block {
            at,
            rule,
            limit,
            large,
            intra,
            plain,
        })
    }
    fn macroblock(&mut self, x: usize, y: usize) {
        let Some(block) = self.block(x, y) else {
            return;
        };
        let Block {
            at,
            rule,
            limit,
            large,
            intra,
            plain,
        } = block;
        self.left_boundary((x, y), rule, limit, intra);
        for e in 1..4 {
            if plain || large && e % 2 == 1 {
                continue;
            }
            let bs = self.inside(&block, e, true);
            self.vertical((x, y), (e, bs), at, rule)
        }
        self.top_boundary((x, y), rule, limit, intra);
        for e in 1..if plain { 1 } else { 4 } {
            // 4:2:2 chroma still has transform edges here.
            if large && e % 2 == 1 && self.format != 2 {
                continue;
            }
            let bs = self.inside(&block, e, false);
            self.horizontal((x, y), (e, bs), (at, rule), None)
        }
    }

    fn left_boundary(&mut self, (x, y): (usize, usize), rule: Rule, limit: i16, intra: bool) {
        let w = self.cols;
        let at = y * w + x;
        let m = self.motion;
        let field = m.kind[at] & FIELD != 0;
        let near = |i: usize| m.slice[i] != 0 && (rule.mode == 0 || m.slice[i] == m.slice[at]);
        // Left edge.
        if x > 0 {
            if self.mbaff && {
                let pair = (y & !1) * w + x - 1;
                near(pair) && (m.kind[pair] & FIELD != 0) != field
            } {
                self.mixed_left(x, y, rule)
            } else if near(at - 1) {
                let p = at - 1;
                let bs = if intra || self.solid(p) {
                    [4; 4]
                } else {
                    self.outside(at, p, true, limit)
                };
                self.vertical((x, y), (0, bs), p, rule)
            }
        }
    }
    fn top_boundary(&mut self, (x, y): (usize, usize), rule: Rule, limit: i16, intra: bool) {
        let w = self.cols;
        let at = y * w + x;
        let m = self.motion;
        let field = m.kind[at] & FIELD != 0;
        let near = |i: usize| m.slice[i] != 0 && (rule.mode == 0 || m.slice[i] == m.slice[at]);
        // Top edge.
        let up = if self.side != 3 || field { 2 * w } else { w };
        if self.mbaff {
            let pair = (y & !1) * w + x;
            if !field && y % 2 == 1 {
                self.top((x, y), at - w, rule, limit)
            } else if pair >= 2 * w && near(pair - 2 * w) {
                let above = pair - 2 * w;

                self.pair_top((x, y), above, (field, intra), (rule, limit))
            }
        } else if at >= up && near(at - up) {
            self.top((x, y), at - up, rule, limit)
        }
    }

    fn pair_top(
        &mut self,
        (x, y): (usize, usize),
        above: usize,
        (field, intra): (bool, bool),
        (rule, limit): (Rule, i16),
    ) {
        let m = self.motion;
        let w = self.cols;
        if m.kind[above] & FIELD != 0 && !field {
            self.mixed_top((x, y), rule, above, intra);
        } else {
            let p = if field && y % 2 == 0 && m.kind[above] & FIELD != 0 {
                above
            } else {
                above + w
            };
            self.top((x, y), p, rule, limit)
        }
    }
    fn mixed_top(&mut self, (x, y): (usize, usize), rule: Rule, above: usize, intra: bool) {
        let w = self.cols;
        let at = y * w + x;
        // The lines of both fields are filtered separately.
        for k in 0..2 {
            let p = above + k * w;
            let bs = std::array::from_fn(|i| {
                if intra || self.solid(p) {
                    3
                } else {
                    1 + (self.coded(at, i, 0) || self.coded(p, i, 3)) as u8
                }
            });
            self.horizontal((x, y), (0, bs), (p, rule), Some(k))
        }
    }
    fn top(&mut self, (x, y): (usize, usize), p: usize, rule: Rule, limit: i16) {
        let m = self.motion;
        let at = y * self.cols + x;
        let field = |i: usize| m.kind[i] & FIELD != 0;
        let mixed = field(at) != field(p);
        let bs = if self.solid(at) || self.solid(p) {
            [if field(at) || field(p) { 3 } else { 4 }; 4]
        } else if mixed {
            std::array::from_fn(|k| 1 + (self.coded(at, k, 0) || self.coded(p, k, 3)) as u8)
        } else {
            self.outside(at, p, false, limit)
        };
        self.horizontal((x, y), (0, bs), (p, rule), None)
    }
    fn strength(
        &self,
        (a, ax, ay): (usize, usize, usize),
        (b, bx, by): (usize, usize, usize),
        limit: i16,
    ) -> u8 {
        if self.coded(a, ax, ay) || self.coded(b, bx, by) {
            2
        } else {
            Self::differs(&self.motion(a, ax, ay), &self.motion(b, bx, by), limit) as u8
        }
    }
    /// Strengths of an edge to a macroblock at the left or above.
    fn outside(&self, at: usize, p: usize, vertical: bool, limit: i16) -> Strengths {
        let kinds = self.motion.kind[at] | self.motion.kind[p];
        // Blocks with the same motion share one comparison.
        let step = match kinds & (SPLIT | FINE) {
            0 => 4,
            SPLIT => 2,
            _ => 1,
        };
        let mut moved = false;
        std::array::from_fn(|k| {
            let (a, b) = if vertical {
                ((at, 0, k), (p, 3, k))
            } else {
                ((at, k, 0), (p, k, 3))
            };
            if k % step == 0 {
                moved = Self::differs(
                    &self.motion(a.0, a.1, a.2),
                    &self.motion(b.0, b.1, b.2),
                    limit,
                )
            }
            if self.coded(a.0, a.1, a.2) || self.coded(b.0, b.1, b.2) {
                2
            } else {
                moved as u8
            }
        })
    }
    /// Strengths of an edge inside a macroblock.
    fn inside(&self, block: &Block, e: usize, vertical: bool) -> Strengths {
        let (at, intra, limit) = (block.at, block.intra, block.limit);
        if intra {
            return [3; 4];
        }
        let kind = self.motion.kind[at];
        let moves = if e == 2 {
            kind & SPLIT != 0
        } else {
            kind & FINE != 0
        };
        std::array::from_fn(|k| {
            let (a, b) = if vertical {
                ((at, e, k), (at, e - 1, k))
            } else {
                ((at, k, e), (at, k, e - 1))
            };
            if moves {
                self.strength(a, b, limit)
            } else {
                2 * (self.coded(a.0, a.1, a.2) || self.coded(b.0, b.1, b.2)) as u8
            }
        })
    }
}
mod edges;
/// Filters a picture behind the macroblocks that are being decoded, and
/// publishes what is finished. Prediction needs the unfiltered row above.
#[derive(Default)]
pub struct Trail {
    /// Macroblocks that each unit still misses.
    left: Vec<usize>,
    /// Rows in a unit.
    unit: usize,
    /// Units with all their macroblocks, and filtered ones.
    ready: usize,
    done: usize,
    /// Nothing follows after this field or frame.
    last: bool,
}
impl Trail {
    pub fn start(&mut self, sps: &Sps, h: &Header, last: bool) {
        let mbaff = sps.mbaff && !h.field();
        self.unit = if h.field() || mbaff { 2 } else { 1 };
        self.left.clear();
        self.left
            .resize(sps.rows / self.unit, sps.cols << mbaff as usize);
        (self.ready, self.done, self.last) = (0, 0, last)
    }
    /// Count a macroblock in a row. Returns whether a unit became ready.
    pub fn step(&mut self, row: usize) -> bool {
        let unit = row / self.unit;
        self.left[unit] -= 1;
        self.left[unit] == 0 && unit == self.ready
    }
    pub fn complete(&self) -> bool {
        self.done == self.left.len()
    }
    /// Publish the motion of all ready units.
    pub fn publish(&mut self, motion: &mut Motion, cols: usize, pic: &Picture) {
        while self.left.get(self.ready) == Some(&0) {
            self.ready += 1
        }
        if self.last {
            let rows = self.ready * self.unit;
            motion.open(rows * cols);
            pic.rows.set(rows)
        }
    }
    /// Filter what no prediction needs any more, and publish it.
    pub fn advance<P: Sample>(&mut self, mut f: Filter<P>, pic: &Picture) {
        let whole = self.ready == self.left.len();
        let to = if whole { self.ready } else { self.ready - 1 };
        f.units(self.done..to);
        self.done = to;
        if !self.last {
            return;
        }
        // The next unit changes three lines above it, in each field.
        let lines = if whole {
            f.rows * 16
        } else {
            (to * self.unit * 16).saturating_sub(4 * self.unit)
        };
        for p in f.planes.iter_mut() {
            p.open(p.all().len() / (f.rows * 16) * lines)
        }
        pic.lines.set(lines)
    }
}
