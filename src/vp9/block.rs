//! Tiles, partitions and block modes (sections 6.4 and 9.3).
use super::header::Header;
use super::probs::{Counts, Probs, bit, tree};
use super::residual::{self, Log};
use super::tables::*;
use crate::pool::Writer;
use crate::range::Reader;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Mv {
    pub y: i16,
    pub x: i16,
}
/// First inter mode: nearest, near, zero and new.
pub const NEAREST: u8 = 10;
pub const NEAR: u8 = 11;
pub const ZERO: u8 = 12;
pub const NEW: u8 = 13;
/// Modes of 8x8 samples.
#[derive(Clone, Copy, Default)]
pub struct Mi {
    pub size: u8,
    /// References from 1, or 0 for intra prediction and an unused second.
    pub refs: [u8; 2],
    pub mode: u8,
    /// Intra modes of each 4x4 block.
    pub modes: [u8; 4],
    pub uv_mode: u8,
    pub filter: u8,
    pub tx: u8,
    pub skip: bool,
    pub segment: u8,
    /// Vectors of each 4x4 block for both references.
    pub mv: [[Mv; 4]; 2],
}
impl Mi {
    pub fn inter(&self) -> bool {
        self.refs[0] > 0
    }
}
/// What the block above or to the left tells about the current one.
#[derive(Clone, Copy, Default)]
struct Near {
    present: bool,
    refs: [u8; 2],
    filter: u8,
    tx: u8,
    skip: bool,
    modes: [u8; 4],
}
impl Near {
    fn intra(&self) -> bool {
        self.refs[0] == 0
    }
    fn dual(&self) -> bool {
        self.refs[1] > 0
    }
    fn has(&self, r: u8) -> usize {
        self.refs.contains(&r) as usize
    }
}
const INTRA_TREE: [i8; 18] = [
    0, 2, -9, 4, -1, 6, 8, 12, -2, 10, -4, -5, -3, 14, -8, 16, -6, -7,
];
const FOUR: [i8; 6] = [0, 2, -1, 4, -2, -3];
const SEGMENT_TREE: [i8; 14] = [2, 4, 6, 8, 10, 12, 0, -1, -2, -3, -4, -5, -6, -7];

/// State of the block contexts along the top of a frame.
#[derive(Default)]
pub struct Above {
    pub nonzero: [Vec<u8>; 3],
    partition: Vec<u8>,
    predicted: Vec<bool>,
}
impl Above {
    pub fn clear(&mut self, cols: usize) {
        let n = cols.next_multiple_of(8);
        for v in &mut self.nonzero {
            v.clear();
            v.resize(2 * n, 0);
        }
        self.partition.clear();
        self.partition.resize(n, 0);
        self.predicted.clear();
        self.predicted.resize(n, false);
    }
}
#[derive(Default)]
pub struct Left {
    pub nonzero: [[u8; 16]; 3],
    partition: [u8; 8],
    predicted: [bool; 8],
}
/// Working memory for parsing a frame.
pub struct Work {
    pub above: Above,
    pub counts: Counts,
    pub log: Log,
    /// Classes of the coefficients of a transform block.
    pub energy: [u8; 1024],
}
impl Default for Work {
    fn default() -> Self {
        Self {
            above: Default::default(),
            counts: Default::default(),
            log: Default::default(),
            energy: [0; 1024],
        }
    }
}
/// A row of superblocks in a tile that is being parsed.
pub struct Tile<'a, 'r> {
    pub h: &'a Header,
    pub probs: &'a Probs,
    pub w: &'a mut Work,
    pub mi: &'a mut Writer<Mi>,
    /// Modes of the frame before, or nothing when they cannot predict.
    pub old_mi: &'a [Mi],
    /// Segments of earlier frames, or nothing when all are zero.
    pub segments: &'a [u8],
    pub r: Reader<'r>,
    pub left: Left,
    /// Columns of this tile.
    pub start: usize,
    pub end: usize,
}
impl Tile<'_, '_> {
    pub fn superblock(&mut self, row: usize, col: usize) -> Option<()> {
        self.w.log.grow();
        self.partition(row, col, 3)
    }
    /// Split an area of 8 << log samples.
    fn partition(&mut self, row: usize, col: usize, log: usize) -> Option<()> {
        let h = self.h;
        if row >= h.rows || col >= h.cols {
            return Some(());
        }
        let n = 1 << log;
        let half = n / 2;
        let mask = 8 >> log;
        let a = self.w.above.partition[col..][..n]
            .iter()
            .fold(0, |a, b| a | b);
        let l = self.left.partition[row & 7..][..n]
            .iter()
            .fold(0, |a, b| a | b);
        let ctx = 4 * log + 2 * (l & mask != 0) as usize + (a & mask != 0) as usize;
        let p: [u8; 3] = if h.modes.intra {
            std::array::from_fn(|i| KP[3 * ctx + i])
        } else {
            std::array::from_fn(|i| self.probs.partition[3 * ctx + i])
        };
        let kind = match (row + half < h.rows, col + half < h.cols) {
            (true, true) => self.r.tree(&FOUR, &p),
            (false, true) => 1 + 2 * self.r.bit(p[1]) as usize,
            (true, false) => 2 + self.r.bit(p[2]) as usize,
            _ => 3,
        };
        if !h.modes.intra {
            for i in 0..=kind.min(2) {
                self.w.counts.partition[3 * ctx + i][(i < kind) as usize] += 1;
            }
        }
        // Sizes are listed as square, tall and wide.
        let square = 3 * log as u8 + 3;
        let size = match kind {
            0 => square,
            1 => square - 1,
            2 => square - 2,
            _ => square - 3,
        };
        if log == 0 || kind == 0 {
            self.block(row, col, size)?;
        } else if kind == 1 {
            self.block(row, col, size)?;
            if row + half < h.rows {
                self.block(row + half, col, size)?;
            }
        } else if kind == 2 {
            self.block(row, col, size)?;
            if col + half < h.cols {
                self.block(row, col + half, size)?;
            }
        } else {
            for i in 0..4 {
                self.partition(row + i / 2 * half, col + i % 2 * half, log - 1)?;
            }
        }
        if log == 0 || kind != 3 {
            // One bit for each size the block does not reach.
            let (wide, high) = match kind {
                0 => (n, n),
                1 => (n, half),
                2 => (half, n),
                _ => (half, half),
            };
            let bits = |n: usize| (15 >> if n == 0 { 0 } else { n.ilog2() + 1 }) as u8;
            self.w.above.partition[col..][..n].fill(bits(wide));
            self.left.partition[row & 7..][..n].fill(bits(high));
        }
        Some(())
    }
    fn near(&self, present: bool, at: usize) -> Near {
        if !present {
            return Near::default();
        }
        let m = &self.mi[at];
        Near {
            present,
            refs: m.refs,
            filter: m.filter,
            tx: m.tx,
            skip: m.skip,
            modes: m.modes,
        }
    }
    fn block(&mut self, row: usize, col: usize, size: u8) -> Option<()> {
        let h = self.h;
        let at = row * h.cols + col;
        let a = self.near(row > 0, at.wrapping_sub(h.cols));
        let l = self.near(col > self.start, at.wrapping_sub(1));
        let (wide, high) = (WIDE[size as usize] as usize, HIGH[size as usize] as usize);
        // The part inside the picture.
        let (cols, rows) = (wide.min(h.cols - col), high.min(h.rows - row));
        let mut m = Mi {
            size,
            ..Mi::default()
        };
        m.segment = self.segment(row, col, [wide, high], [cols, rows]);
        m.skip = h.seg.feature(m.segment, 3).is_some() || {
            let i = a.skip as usize + l.skip as usize;
            bit(&mut self.r, self.probs.skip[i], &mut self.w.counts.skip[i])
        };
        let inter = !h.modes.intra
            && match h.seg.feature(m.segment, 2) {
                Some(r) => r != 0,
                None => {
                    let i = match (a.present, l.present) {
                        (true, true) if a.intra() && l.intra() => 3,
                        (true, true) => (a.intra() || l.intra()) as usize,
                        (true, false) => 2 * a.intra() as usize,
                        (false, true) => 2 * l.intra() as usize,
                        _ => 0,
                    };
                    bit(
                        &mut self.r,
                        self.probs.inter[i],
                        &mut self.w.counts.inter[i],
                    )
                }
            };
        let largest = MAX_TX[size as usize];
        m.tx = if h.modes.tx == 4 && size >= BLOCK_8X8 && !(inter && m.skip) {
            self.tx_size(largest, a, l)
        } else {
            largest.min(h.modes.tx.min(3) as u8)
        };
        if inter {
            self.inter_modes(&mut m, row, col, a, l)?;
        } else {
            self.intra_modes(&mut m, a, l);
        }
        for line in self.mi[at..].chunks_mut(h.cols).take(rows) {
            line[..cols].fill(m);
        }
        self.w.log.blocks.push([row as u16, col as u16]);
        let coded = residual::parse(self, &m, row, col);
        if inter && size >= BLOCK_8X8 && !coded && !m.skip {
            for line in self.mi[at..].chunks_mut(h.cols).take(rows) {
                for m in &mut line[..cols] {
                    m.skip = true;
                }
            }
        }
        Some(())
    }
    fn segment(&mut self, row: usize, col: usize, block: [usize; 2], inside: [usize; 2]) -> u8 {
        let seg = &self.h.seg;
        if !seg.enabled {
            return 0;
        }
        if self.h.modes.intra {
            return if seg.update_map {
                self.r.tree(&SEGMENT_TREE, &seg.tree) as u8
            } else {
                0
            };
        }
        let at = row * self.h.cols + col;
        if !seg.update_map {
            return old_segment(
                self.segments.get(at..).unwrap_or_default(),
                self.h.cols,
                inside,
            );
        }
        if !seg.temporal {
            return self.r.tree(&SEGMENT_TREE, &seg.tree) as u8;
        }
        let above = &mut self.w.above.predicted[col..][..block[0]];
        let left = &mut self.left.predicted[row & 7..][..block[1]];
        let ctx = above[0] as usize + left[0] as usize;
        let predicted = self.r.bit(seg.predict[ctx]);
        above.fill(predicted);
        left.fill(predicted);
        if predicted {
            old_segment(
                self.segments.get(at..).unwrap_or_default(),
                self.h.cols,
                inside,
            )
        } else {
            self.r.tree(&SEGMENT_TREE, &seg.tree) as u8
        }
    }
    fn tx_size(&mut self, largest: u8, a: Near, l: Near) -> u8 {
        let mut above = if a.present && !a.skip { a.tx } else { largest };
        let mut left = if l.present && !l.skip { l.tx } else { largest };
        if !l.present {
            left = above;
        }
        if !a.present {
            above = left;
        }
        let at = largest as usize * 6 + 3 * (above + left > largest) as usize;
        let mut tx = 0;
        while tx < largest {
            let i = at + tx as usize;
            if !bit(&mut self.r, self.probs.tx[i], &mut self.w.counts.tx[i]) {
                break;
            }
            tx += 1;
        }
        tx
    }
    fn intra_modes(&mut self, m: &mut Mi, a: Near, l: Near) {
        let (w, h) = match m.size {
            0 => (1, 1),
            1 => (1, 2),
            2 => (2, 1),
            _ => (2, 2),
        };
        for y in (0..2).step_by(h) {
            for x in (0..2).step_by(w) {
                let mode = if self.h.modes.intra {
                    let above = if y == 0 { a.modes[2 + x] } else { m.modes[x] };
                    let left = if x == 0 {
                        l.modes[1 + 2 * y]
                    } else {
                        m.modes[2 * y]
                    };
                    let p = &KY[(above as usize * 10 + left as usize) * 9..];
                    self.r.tree(&INTRA_TREE, p)
                } else {
                    // Blocks are grouped by their smaller side.
                    let at = (m.size as usize / 3).min(3) * 9;
                    let (p, c) = (&self.probs.y[at..], &mut self.w.counts.y[at..]);
                    tree(&mut self.r, &INTRA_TREE, p, c)
                };
                for b in y..y + h {
                    m.modes[2 * b + x..][..w].fill(mode as u8);
                }
            }
        }
        m.mode = m.modes[3];
        let at = m.mode as usize * 9;
        m.uv_mode = if self.h.modes.intra {
            self.r.tree(&INTRA_TREE, &KU[at..])
        } else {
            let (p, c) = (&self.probs.uv[at..], &mut self.w.counts.uv[at..]);
            tree(&mut self.r, &INTRA_TREE, p, c)
        } as u8;
    }
    fn inter_modes(&mut self, m: &mut Mi, row: usize, col: usize, a: Near, l: Near) -> Option<()> {
        let h = self.h;
        m.refs = match h.seg.feature(m.segment, 2) {
            Some(r) => [r as u8, 0],
            None => self.references(a, l),
        };
        let dual = m.refs[1] > 0;
        let mut best = [[Mv::default(); 2]; 2];
        let mut ctx = 0;
        for i in 0..1 + dual as usize {
            let (list, c) = self.candidates(m, m.refs[i], row, col, None);
            if i == 0 {
                ctx = c;
            }
            best[i] = list.map(|v| if self.fine(v) { v } else { coarse(v) });
        }
        let small = m.size < BLOCK_8X8;
        if h.seg.feature(m.segment, 3).is_some() {
            if small {
                return None;
            }
            m.mode = ZERO;
        } else if !small {
            m.mode = self.inter_mode(ctx);
        }
        m.filter = if h.modes.filter == 4 {
            let of = |n: Near| if n.intra() { 3 } else { n.filter as usize };
            let ctx = match (of(l), of(a)) {
                (l, a) if l == a || a == 3 => l,
                (3, a) => a,
                _ => 3,
            };
            let at = ctx * 2;
            let (p, c) = (&self.probs.filter[at..], &mut self.w.counts.filter[at..]);
            tree(&mut self.r, &[0, 2, -1, -2], p, c) as u8
        } else {
            h.modes.filter as u8
        };
        let (w, high) = match m.size {
            0 => (1, 1),
            1 => (1, 2),
            2 => (2, 1),
            _ => (2, 2),
        };
        for y in (0..2).step_by(high) {
            for x in (0..2).step_by(w) {
                if small {
                    m.mode = self.inter_mode(ctx);
                }
                let mut mv = [Mv::default(); 2];
                for i in 0..1 + dual as usize {
                    mv[i] = match m.mode {
                        NEW => self.read_mv(best[i][0]),
                        ZERO => Mv::default(),
                        mode if small => {
                            let near = self.small_candidates(m, i, row, col, 2 * y + x);
                            near[(mode - NEAREST) as usize]
                        }
                        mode => best[i][(mode - NEAREST) as usize],
                    };
                }
                for b in y..y + high {
                    for i in 0..2 {
                        m.mv[i][2 * b + x..][..w].fill(mv[i]);
                    }
                }
            }
        }
        Some(())
    }
    fn inter_mode(&mut self, ctx: usize) -> u8 {
        let at = ctx * 3;
        let (p, c) = (&self.probs.mode[at..], &mut self.w.counts.mode[at..]);
        NEAREST + tree(&mut self.r, &[-2, 2, 0, 4, -1, -3], p, c) as u8
    }
    /// Choose the references. Neighbours are ordered by how many they use, as
    /// the contexts do not tell above from left.
    fn references(&mut self, a: Near, l: Near) -> [u8; 2] {
        let h = self.h;
        let (fixed, first, second) = if h.bias[1] == h.bias[2] {
            (3, 1, 2)
        } else if h.bias[1] == h.bias[3] {
            (2, 1, 3)
        } else {
            (1, 2, 3)
        };
        let flip = h.bias[fixed as usize];
        // The one of two references that is not fixed.
        let variable = |n: &Near| n.refs[(n.dual() && !flip) as usize];
        let mut both = [a, l];
        if !a.present {
            both.swap(0, 1);
        }
        let near = &mut both[..a.present as usize + l.present as usize];
        near.sort_unstable_by_key(|n| (n.dual(), !n.intra()));
        let near = &*near;
        let count = near.len();
        let mut compound = h.modes.references == 1;
        if h.modes.references == 2 {
            let ctx = match near {
                [] => 1,
                [a] if a.dual() => 3,
                [a] => a.has(fixed),
                [a, ..] if a.dual() => 4,
                [a, b, ..] if b.dual() => 2 + (a.intra() || a.refs[0] == fixed) as usize,
                [a, b, ..] => a.has(fixed) ^ b.has(fixed),
            };
            let (p, c) = (self.probs.comp[ctx], &mut self.w.counts.comp[ctx]);
            compound = bit(&mut self.r, p, c);
        }
        let intra = near.iter().filter(|n| n.intra()).count();
        // Intra neighbours come first.
        let near = &near[intra..];
        if compound {
            let ctx = match near {
                [] => 2,
                [a] => {
                    let other = (variable(a) != second) as usize;
                    if count == 2 {
                        1 + 2 * other
                    } else {
                        (3 + a.dual() as usize) * other
                    }
                }
                [a, b, ..] => {
                    let (x, y) = (variable(a), variable(b));
                    if x == second && y == second {
                        0
                    } else if !b.dual() {
                        if (x == fixed && y == first) || (x == first && y == fixed) {
                            4
                        } else if x == y {
                            3
                        } else {
                            1
                        }
                    } else if !a.dual() {
                        if y == second {
                            1
                        } else if x == second {
                            2
                        } else {
                            4
                        }
                    } else if x == y {
                        4
                    } else {
                        2
                    }
                }
            };
            let (p, c) = (self.probs.comp_ref[ctx], &mut self.w.counts.comp_ref[ctx]);
            let r = if bit(&mut self.r, p, c) {
                second
            } else {
                first
            };
            return if flip { [r, fixed] } else { [fixed, r] };
        }
        let (one, two) = match near {
            [] => (2, 2),
            [a] if a.dual() => (
                1 + a.has(1),
                if count == 2 {
                    1 + 2 * a.has(2)
                } else {
                    3 * a.has(2)
                },
            ),
            [a] => (
                4 * a.has(1),
                if a.refs[0] == 1 {
                    1 + count
                } else {
                    4 * a.has(2)
                },
            ),
            [a, b, ..] if a.dual() => (
                1 + (a.has(1) | b.has(1)),
                if a.refs == b.refs { 3 * a.has(2) } else { 2 },
            ),
            [a, b, ..] if b.dual() => (
                3 * a.has(1) + b.has(1),
                match a.refs[0] {
                    1 => 1 + 2 * b.has(2),
                    2 => 3 + b.has(2),
                    _ => b.has(2),
                },
            ),
            [a, b, ..] => {
                let last = a.has(1) + b.has(1);
                let golden = a.has(2) + b.has(2);
                (2 * last, [2 * golden, 4 * golden, 3][last])
            }
        };
        let mut read = |i: usize| {
            bit(
                &mut self.r,
                self.probs.single[i],
                &mut self.w.counts.single[i],
            )
        };
        if !read(2 * one) {
            [1, 0]
        } else {
            [2 + read(2 * two + 1) as u8, 0]
        }
    }
    /// Whether vectors near this one have their finest precision.
    fn fine(&self, v: Mv) -> bool {
        self.h.modes.hp && v.x.unsigned_abs() < 64 && v.y.unsigned_abs() < 64
    }
    fn read_mv(&mut self, base: Mv) -> Mv {
        let fine = self.fine(base);
        let joint = tree(&mut self.r, &FOUR, &self.probs.mv, &mut self.w.counts.mv);
        let mut mv = base;
        if joint & 2 != 0 {
            mv.y = mv.y.wrapping_add(self.mv_part(0, fine));
        }
        if joint & 1 != 0 {
            mv.x = mv.x.wrapping_add(self.mv_part(1, fine));
        }
        mv
    }
    fn mv_part(&mut self, part: usize, fine: bool) -> i16 {
        #[rustfmt::skip]
        const CLASSES: [i8; 20] = [
            0, 2, -1, 4, 6, 8, -2, -3, 10, 12, -4, -5, -6, 14, 16, 18, -7, -8, -9, -10,
        ];
        let hp = self.h.modes.hp;
        let (r, p, c) = (&mut self.r, &self.probs.mv, &mut self.w.counts.mv);
        let at = 3 + part * 22;
        let negative = bit(r, p[at], &mut c[at]);
        let class = tree(r, &CLASSES, &p[at + 1..], &mut c[at + 1..]);
        let (whole, offset) = if class == 0 {
            let v = bit(r, p[at + 11], &mut c[at + 11]) as usize;
            (v, v * 3)
        } else {
            let mut v = 1 << class;
            for k in 0..class {
                v |= (bit(r, p[at + 12 + k], &mut c[at + 12 + k]) as usize) << k;
            }
            (v, 6)
        };
        let at = 47 + part * 9 + offset;
        let fraction = tree(r, &FOUR, &p[at..], &mut c[at..]);
        let at = 65 + part * 2 + (class > 0) as usize;
        let last = if fine {
            bit(r, p[at], &mut c[at])
        } else {
            // An omitted bit still counts in frames that may have it.
            c[at][1] += hp as u32;
            true
        };
        let v = (whole * 8 + fraction * 2 + last as usize + 1) as i16;
        if negative { -v } else { v }
    }
    /// Vectors of nearby blocks, and the context for the mode (section 6.5).
    fn candidates(
        &self,
        m: &Mi,
        r: u8,
        row: usize,
        col: usize,
        sub: Option<usize>,
    ) -> ([Mv; 2], usize) {
        let h = self.h;
        let mut list = List::default();
        let places = SEARCH[m.size as usize].as_chunks::<2>().0;
        let place = |[y, x]: [i8; 2]| {
            let (y, x) = (row as isize + y as isize, col as isize + x as isize);
            let inside =
                y >= 0 && y < h.rows as isize && x >= self.start as isize && x < self.end as isize;
            inside.then(|| &self.mi[y as usize * h.cols + x as usize])
        };
        let mut weight = 0;
        for &p in &places[..2] {
            let Some(n) = place(p) else { continue };
            weight += match n.mode {
                NEAREST | NEAR => 0,
                ZERO => 3,
                NEW => 1,
                _ => 9,
            };
            let k = match sub {
                None => 3,
                Some(b) if p[1] == 0 => 2 + b % 2,
                Some(b) => 1 + b / 2 * 2,
            };
            if let Some(i) = n.refs.iter().position(|&v| v == r) {
                list.add(n.mv[i][k]);
            }
        }
        let ctx = match weight {
            0 => 2,
            1 | 4 => 3,
            2 => 4,
            3 => 1,
            6 => 0,
            18 => 6,
            _ => 5,
        };
        let old = self.old_mi.get(row * h.cols + col);
        let same = |list: &mut List, n: &Mi| {
            if let Some(i) = n.refs.iter().position(|&v| v == r) {
                list.add(n.mv[i][3]);
            }
        };
        let turned = |v: Mv, from: u8| {
            if h.bias[from as usize] != h.bias[r as usize] {
                Mv {
                    y: v.y.wrapping_neg(),
                    x: v.x.wrapping_neg(),
                }
            } else {
                v
            }
        };
        let different = |list: &mut List, n: &Mi| {
            let [a, b] = [n.mv[0][3], n.mv[1][3]];
            if n.refs[0] > 0 && n.refs[0] != r {
                list.add(turned(a, n.refs[0]));
            }
            if n.refs[1] > 0 && n.refs[1] != r && a != b {
                list.add(turned(b, n.refs[1]));
            }
        };
        'search: {
            for &p in &places[2..] {
                if list.count == 2 {
                    break 'search;
                }
                if let Some(n) = place(p) {
                    same(&mut list, n);
                }
            }
            if let Some(n) = old {
                same(&mut list, n);
            }
            for &p in places {
                if list.count == 2 {
                    break 'search;
                }
                if let Some(n) = place(p) {
                    different(&mut list, n);
                }
            }
            if let Some(n) = old {
                different(&mut list, n);
            }
        }
        let range = |at: usize, size: u8, all: usize| {
            let low = -((at * 64) as i32) - 128;
            let high = (all as i32 - size as i32 - at as i32) * 64 + 128;
            (low, high.max(low))
        };
        let y = range(row, HIGH[m.size as usize], h.rows);
        let x = range(col, WIDE[m.size as usize], h.cols);
        let clamp = |v: Mv| Mv {
            y: (v.y as i32).clamp(y.0, y.1) as i16,
            x: (v.x as i32).clamp(x.0, x.1) as i16,
        };
        (list.mv.map(clamp), ctx)
    }
    /// Nearest and near vectors of a 4x4 block.
    fn small_candidates(&self, m: &Mi, i: usize, row: usize, col: usize, b: usize) -> [Mv; 2] {
        let (list, _) = self.candidates(m, m.refs[i], row, col, Some(b));
        let done = &m.mv[i];
        let (first, others) = match b {
            0 => return list,
            1 | 2 => (done[0], [list[0], list[1], list[1], list[1]]),
            _ => (done[2], [done[1], done[0], list[0], list[1]]),
        };
        let near = others.into_iter().find(|&v| v != first);
        [first, near.unwrap_or_default()]
    }
}
/// Smallest segment of an area in the map of earlier frames.
fn old_segment(map: &[u8], stride: usize, [w, h]: [usize; 2]) -> u8 {
    if map.is_empty() {
        return 0;
    }
    let lines = map.chunks(stride).take(h).map(|line| &line[..w]);
    lines.flatten().fold(7, |a, &b| a.min(b))
}
/// Up to two different vectors.
#[derive(Default)]
struct List {
    mv: [Mv; 2],
    count: usize,
}
impl List {
    fn add(&mut self, v: Mv) {
        if self.count == 0 || self.count == 1 && v != self.mv[0] {
            self.mv[self.count] = v;
            self.count += 1;
        }
    }
}
/// Drop the lowest bit, towards zero.
fn coarse(v: Mv) -> Mv {
    Mv {
        y: v.y / 2 * 2,
        x: v.x / 2 * 2,
    }
}
