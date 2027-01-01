//! Tiles, partitions and block modes (sections 6.4 and 9.3).
use super::header::Header;
use super::probs::{Counts, Probs, bit, tree};
use super::residual::{self, Log};
use super::tables::*;
use crate::pool::Writer;
use crate::range::Reader;

mod candidates;
mod motion;
mod references;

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
    fn subblock_size(&self) -> (usize, usize) {
        match self.size {
            0 => (1, 1),
            1 => (1, 2),
            2 => (2, 1),
            _ => (2, 2),
        }
    }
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

        let kind = self.partition_kind(row, col, log);

        if kind == 3 && log > 0 {
            return self.children(row, col, log, half);
        }
        // Sizes are listed as square, tall and wide.
        let size = 3 * log as u8 + 3 - kind as u8;
        self.block(row, col, size)?;
        if log > 0 {
            if kind == 1 && row + half < h.rows {
                self.block(row + half, col, size)?;
            }
            if kind == 2 && col + half < h.cols {
                self.block(row, col + half, size)?;
            }
        }
        self.partition_context(row, col, kind, n);
        Some(())
    }

    fn children(&mut self, row: usize, col: usize, log: usize, half: usize) -> Option<()> {
        for i in 0..4 {
            self.partition(row + i / 2 * half, col + i % 2 * half, log - 1)?;
        }

        Some(())
    }
    fn partition_kind(&mut self, row: usize, col: usize, log: usize) -> usize {
        let h = self.h;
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
        kind
    }
    fn partition_context(&mut self, row: usize, col: usize, kind: usize, n: usize) {
        let half = n / 2;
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

        let inter = self.block_modes(&mut m, [row, col], a, l)?;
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

    fn block_modes(&mut self, m: &mut Mi, at: [usize; 2], a: Near, l: Near) -> Option<bool> {
        let h = self.h;
        let size = m.size;
        m.skip = h.seg.feature(m.segment, 3).is_some() || {
            let i = a.skip as usize + l.skip as usize;
            bit(&mut self.r, self.probs.skip[i], &mut self.w.counts.skip[i])
        };

        let inter = !h.modes.intra && self.predicted(m, a, l);
        let largest = MAX_TX[size as usize];
        m.tx = if h.modes.tx == 4 && size >= BLOCK_8X8 && !(inter && m.skip) {
            self.tx_size(largest, a, l)
        } else {
            largest.min(h.modes.tx.min(3) as u8)
        };
        if inter {
            self.inter_modes(m, at, a, l)?;
        } else {
            self.intra_modes(m, a, l);
        }

        Some(inter)
    }
    fn predicted(&mut self, m: &Mi, a: Near, l: Near) -> bool {
        match self.h.seg.feature(m.segment, 2) {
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
        }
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

        if !seg.update_map || seg.temporal && self.predicted_segment(row, col, block) {
            old_segment(
                self.segments.get(at..).unwrap_or_default(),
                self.h.cols,
                inside,
            )
        } else {
            self.r.tree(&SEGMENT_TREE, &seg.tree) as u8
        }
    }

    fn predicted_segment(&mut self, row: usize, col: usize, block: [usize; 2]) -> bool {
        let seg = &self.h.seg;
        let above = &mut self.w.above.predicted[col..][..block[0]];
        let left = &mut self.left.predicted[row & 7..][..block[1]];
        let ctx = above[0] as usize + left[0] as usize;
        let predicted = self.r.bit(seg.predict[ctx]);
        above.fill(predicted);
        left.fill(predicted);

        predicted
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
        let (w, h) = m.subblock_size();
        for y in (0..2).step_by(h) {
            for x in (0..2).step_by(w) {
                let mode = self.luma_mode(m, a, l, [x, y]);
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

    fn luma_mode(&mut self, m: &Mi, a: Near, l: Near, [x, y]: [usize; 2]) -> usize {
        if self.h.modes.intra {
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
        }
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
