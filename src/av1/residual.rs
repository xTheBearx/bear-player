//! Transform blocks: coefficient syntax and dequantisation (sections 5.11.34
//! to 5.11.41 and 7.12.3).
use super::block::{BLOCK_64X64, Block, TX_64X64, Tile};
use super::header::{Header, Sequence};
use super::tables::*;
use super::transform::IDTX;
use std::sync::LazyLock;

mod levels;
mod walk;
pub use walk::{Spot, Walk};

/// Level storage has room for the neighbours of the last row and column.
const ROW: usize = 36;
pub struct Coeffs {
    levels: [u8; ROW * ROW + 4],
    /// Values as they are logged.
    values: [i32; 32 * 32],
}
impl Default for Coeffs {
    fn default() -> Self {
        Self {
            levels: [0; ROW * ROW + 4],
            values: [0; 32 * 32],
        }
    }
}

/// Coefficients of a transform block. The next `count` values of the log are
/// those that are not zero, above their positions in the lowest 10 bits.
#[derive(Clone, Copy)]
pub struct Unit {
    pub eob: u16,
    pub count: u16,
    pub kind: u8,
    /// Rows up to the last one with a value.
    pub rows: u8,
}
/// A coefficient in coding order with the parts of its contexts that only
/// depend on the position.
#[derive(Clone, Copy)]
struct Entry {
    pos: u16,
    level: u16,
    base: u8,
    br: u8,
}
const CLASS_2D: usize = 0;
const HORIZONTAL: usize = 1;
const VERTICAL: usize = 2;
static SCANS: LazyLock<[[Vec<Entry>; 19]; 3]> =
    LazyLock::new(|| std::array::from_fn(|class| std::array::from_fn(|tx| scan(class, tx))));

fn order(class: usize, w: usize, h: usize) -> Vec<(usize, usize)> {
    match class {
        VERTICAL => (0..h).flat_map(|r| (0..w).map(move |c| (r, c))).collect(),
        HORIZONTAL => (0..w).flat_map(|c| (0..h).map(move |r| (r, c))).collect(),
        _ => (0..w + h - 1)
            .flat_map(|s| {
                let rows = (s + 1usize).saturating_sub(w)..=s.min(h - 1);
                let down = if w == h { s & 1 == 1 } else { w < h };
                let mut line: Vec<_> = rows.map(|r| (r, s - r)).collect();
                if !down {
                    line.reverse();
                }
                line
            })
            .collect(),
    }
}
fn scan(class: usize, tx: usize) -> Vec<Entry> {
    let adjusted = TX_ADJUSTED[tx] as usize;
    let (w, h) = (1 << TX_WIDTH_LOG2[adjusted], 1 << TX_HEIGHT_LOG2[adjusted]);
    let order = order(class, w, h);
    let entry = |(r, c): (usize, usize)| {
        let (base, br) = match class {
            CLASS_2D => (
                COEFF_BASE_CTX_OFFSET[tx][r.min(4)][c.min(4)],
                if r < 2 && c < 2 { 7 } else { 14 },
            ),
            _ => {
                let i = if class == VERTICAL { r } else { c };
                (26 + 5 * i.min(2) as u8, if i == 0 { 7 } else { 14 })
            }
        };
        Entry {
            pos: (r * w + c) as u16,
            level: (r * ROW + c) as u16,
            base,
            br: if r + c == 0 { 0 } else { br },
        }
    };
    order.into_iter().map(entry).collect()
}

/// Quantiser matrices of every level, plane type and transform size.
static MATRICES: LazyLock<Vec<[[Vec<u8>; 19]; 2]>> = LazyLock::new(|| {
    let data: &[u8; 31200] = include_bytes!("qm.bin");
    data.as_chunks::<{ 2 * 1040 }>()
        .0
        .iter()
        .map(|level| {
            std::array::from_fn(|plane| {
                let (half, wide) = level[plane * 1040..][..1040].split_at(528);
                std::array::from_fn(|tx| matrix(half, wide, tx))
            })
        })
        .collect()
});
/// Sample the matrix of a size from the lower half of the symmetric 32x32
/// matrix or from the matrix 32 wide and 16 high.
fn matrix(half: &[u8], wide: &[u8], tx: usize) -> Vec<u8> {
    let adjusted = TX_ADJUSTED[tx] as usize;
    let (w, h) = (1 << TX_WIDTH_LOG2[adjusted], 1 << TX_HEIGHT_LOG2[adjusted]);
    let (full_w, full_h) = match usize::cmp(&w, &h) {
        std::cmp::Ordering::Equal => (32, 32),
        std::cmp::Ordering::Less => (16, 32),
        std::cmp::Ordering::Greater => (32, 16),
    };
    let at = |r: usize, c: usize| match (full_w, full_h) {
        (32, 32) => {
            let (a, b) = (r.max(c), r.min(c));
            half[a * (a + 1) / 2 + b]
        }
        (32, _) => wide[r * 32 + c],
        _ => wide[c * 32 + r],
    };
    let (rx, ry) = (full_w / w, full_h / h);
    let (px, py) = (rx.div_ceil(2) - 1, ry.div_ceil(2) - 1);
    (0..h)
        .flat_map(|r| (0..w).map(move |c| (r, c)))
        .map(|(r, c)| at(ry * r + py, rx * c + px))
        .collect()
}

const INTRA_TYPES: [&[u8]; 3] = [&[], &[9, 0, 10, 11, 3, 1, 2], &[9, 0, 3, 1, 2]];
const INTER_TYPES: [&[u8]; 4] = [
    &[],
    &[9, 10, 11, 12, 13, 14, 15, 0, 1, 2, 4, 5, 3, 6, 7, 8],
    &[9, 10, 11, 0, 1, 2, 4, 5, 3, 6, 7, 8],
    &[9, 0],
];
/// Transform types allowed in each set, a bit per type.
const INTRA_SETS: [u16; 3] = [1, 0x0e0f, 0x020f];
const INTER_SETS: [u16; 4] = [1, 0xffff, 0x0fff, 0x0201];

fn tx_size(w: usize, h: usize) -> usize {
    let (w, h) = (w.ilog2() as u8, h.ilog2() as u8);
    (0..19)
        .find(|&i| TX_WIDTH_LOG2[i] == w && TX_HEIGHT_LOG2[i] == h)
        .unwrap_or(0)
}

impl Tile<'_, '_> {
    /// Parse the residual of a block.
    pub fn residual(&mut self) {
        let map = std::mem::take(&mut self.m.inter_tx);
        let walk = Walk {
            s: self.s,
            h: self.h,
            inter_tx: &map,
            stride: self.m.stride,
        };
        let block = self.b;
        walk.each(&block, |at| self.coefficients(at));
        self.m.inter_tx = map
    }
    fn tx_set(&self, tx: usize) -> usize {
        let (small, large) = (TX_SQR[tx], TX_SQR_UP[tx]);
        if large > 3 {
            0
        } else if self.b.mi.inter {
            match (self.h.reduced_tx || large == 3, small) {
                (true, _) => 3,
                (_, 2) => 2,
                _ => 1,
            }
        } else {
            match (large == 3, self.h.reduced_tx || small == 2) {
                (true, _) => 0,
                (_, true) => 2,
                _ => 1,
            }
        }
    }
    fn read_tx_type(&mut self, tx: usize) -> u8 {
        let set = self.tx_set(tx);
        if set == 0 || self.h.segment_q(self.b.mi.segment as usize, self.h.q) == 0 {
            return 0;
        }
        let size = TX_SQR[tx] as usize;
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        if self.b.mi.inter {
            let v = match set {
                1 => sym.read(&mut d.inter_tx_type_set1[size.min(1)]),
                2 => sym.read(&mut d.inter_tx_type_set2),
                _ => sym.read(&mut d.inter_tx_type_set3[size.min(3)]),
            };
            INTER_TYPES[set][v]
        } else {
            let mode = match self.b.filter_intra {
                Some(k) => [0, 1, 2, 6, 0][k],
                None => self.b.mi.mode as usize,
            };
            let v = if set == 1 {
                sym.read(&mut d.intra_tx_type_set1[size.min(1)][mode])
            } else {
                sym.read(&mut d.intra_tx_type_set2[size.min(2)][mode])
            };
            INTRA_TYPES[set][v]
        }
    }
    fn chroma_tx_type(&self, tx: usize, x4: usize, y4: usize) -> u8 {
        if self.b.lossless || TX_SQR_UP[tx] > 3 {
            return 0;
        }
        let set = self.tx_set(tx);
        let (kind, allowed) = if self.b.mi.inter {
            let x = self.b.col.max(x4 << self.s.sx) & 31;
            let y = self.b.row.max(y4 << self.s.sy) & 31;
            (self.t.tx_types.0[y * 32 + x], INTER_SETS[set])
        } else {
            (MODE_TO_TXFM[self.b.mi.uv_mode as usize], INTRA_SETS[set])
        };
        if allowed >> kind & 1 == 1 { kind } else { 0 }
    }
    fn coefficient_context(&self, at: Spot, (w4, h4): (usize, usize)) -> (usize, usize, usize) {
        let plane = at.plane;
        let (x4, y4) = (at.x / 4, at.y / 4);
        let (sx, sy) = if plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        };
        let ly = y4 & (31 >> sy);
        // Contexts outside of the frame do not count.
        let on_w = w4.min((self.h.mi_cols >> sx) - x4);
        let on_h = h4.min((self.h.mi_rows >> sy) - y4);
        let above = &self.t.above.level[plane][x4..x4 + on_w];
        let left = &self.t.left.level[plane][ly..ly + on_h];
        let above_dc = &self.t.above.dc[plane][x4..x4 + on_w];
        let left_dc = &self.t.left.dc[plane][ly..ly + on_h];
        let size = SUBSAMPLED_SIZE[self.b.mi.size as usize][sx][sy] as usize;
        let (bw, bh) = (MI_W[size] as usize, MI_H[size] as usize);
        let any = |v: &[u8]| v.iter().any(|&v| v != 0);
        let ctx = if plane == 0 {
            luma_context(above, left, (bw, bh) == (w4, h4))
        } else {
            7 + (any(above) || any(above_dc)) as usize
                + (any(left) || any(left_dc)) as usize
                + 3 * (bw * bh > w4 * h4) as usize
        };
        (ctx, dc_context(above_dc, left_dc), ly)
    }
    fn coefficient_type(&mut self, at: Spot, (w4, h4): (usize, usize), zero: bool) -> u8 {
        let Spot { plane, tx, .. } = at;
        let (x4, y4) = (at.x / 4, at.y / 4);
        let mut tx_type = 0;
        if plane == 0 {
            if !zero && !self.b.lossless {
                tx_type = self.read_tx_type(tx);
            }
            for line in self.t.tx_types.0[(y4 & 31) * 32..].chunks_mut(32).take(h4) {
                line[x4 & 31..][..w4].fill(tx_type);
            }
        } else if !zero {
            tx_type = self.chroma_tx_type(tx, x4, y4);
        }
        tx_type
    }
    fn coefficients(&mut self, at: Spot) {
        let Spot { plane, tx, .. } = at;
        let x4 = at.x / 4;
        let (w4, h4) = (1 << TX_WIDTH_LOG2[tx] >> 2, 1 << TX_HEIGHT_LOG2[tx] >> 2);
        let size_ctx = (TX_SQR[tx] + TX_SQR_UP[tx]).div_ceil(2) as usize;
        let kind = (plane > 0) as usize;
        let (ctx, dc_ctx, ly) = self.coefficient_context(at, (w4, h4));
        let zero = self.c.sym.flag(&mut self.c.cdf.txb_skip[size_ctx][ctx]);
        let tx_type = self.coefficient_type(at, (w4, h4), zero);
        let (level, category) = if zero {
            self.t.log.units.push(Unit {
                eob: 0,
                count: 0,
                kind: 0,
                rows: 0,
            });
            (0, 0)
        } else {
            self.read_levels(plane, tx, tx_type, [size_ctx, kind, dc_ctx])
        };
        self.t.above.level[plane][x4..x4 + w4].fill(level);
        self.t.above.dc[plane][x4..x4 + w4].fill(category);
        self.t.left.level[plane][ly..ly + h4].fill(level);
        self.t.left.dc[plane][ly..ly + h4].fill(category);
    }
}

fn luma_context(above: &[u8], left: &[u8], full: bool) -> usize {
    let max = |v: &[u8]| v.iter().fold(0, |a, &b| a.max(b));
    let (a, l) = (max(above), max(left));
    if full {
        0
    } else {
        match (a.min(l), a.max(l)) {
            (0, 0) => 1,
            (0, v) => 2 + (v > 3) as usize,
            (_, ..=3) => 4,
            (..=3, _) => 5,
            _ => 6,
        }
    }
}
fn dc_context(above_dc: &[u8], left_dc: &[u8]) -> usize {
    let sign_sum: i32 = above_dc
        .iter()
        .chain(left_dc)
        .map(|&v| [0, -1, 1][v as usize % 3])
        .sum();
    match sign_sum.signum() {
        -1 => 1,
        v => 2 * v as usize,
    }
}
const _: () = assert!(TX_64X64 == 4);

#[test]
fn coefficient_scans_do_not_alias_or_cross_scratch_rows() {
    for class in SCANS.iter() {
        for scan in class {
            let mut indices = vec![false; scan.len()];
            for entry in scan {
                let i = entry.pos as usize;
                assert!(!indices[i]);
                indices[i] = true;
                assert!((entry.level as usize) % ROW < 32);
                assert!((entry.level as usize) / ROW < 32);
            }
        }
    }
}

#[test]
fn coefficient_skip_and_dc_contexts_respect_ties_and_full_blocks() {
    assert_eq!(luma_context(&[7], &[5], true), 0);
    assert_eq!(luma_context(&[0], &[0], false), 1);
    assert_eq!(luma_context(&[3], &[4], false), 5);
    assert_eq!(luma_context(&[4], &[7], false), 6);
    assert_eq!(dc_context(&[1], &[2]), 0);
    assert_eq!(dc_context(&[1, 0], &[1, 2]), 1);
    assert_eq!(dc_context(&[2], &[]), 2);
}
