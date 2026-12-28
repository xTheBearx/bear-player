//! Transform blocks: coefficient syntax and dequantisation (sections 5.11.34
//! to 5.11.41 and 7.12.3).
use super::block::{BLOCK_64X64, TX_64X64, Tile, modes};
use super::intra::Place;
use super::tables::*;
use super::transform::{self, IDTX};
use std::sync::LazyLock;

/// Level storage has room for the neighbours of the last row and column.
const ROW: usize = 36;
pub struct Coeffs {
    levels: [u8; ROW * ROW + 4],
    pub values: [i32; 32 * 32],
}
impl Default for Coeffs {
    fn default() -> Self {
        Self {
            levels: [0; ROW * ROW + 4],
            values: [0; 32 * 32],
        }
    }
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

fn scan(class: usize, tx: usize) -> Vec<Entry> {
    let adjusted = TX_ADJUSTED[tx] as usize;
    let (w, h) = (1 << TX_WIDTH_LOG2[adjusted], 1 << TX_HEIGHT_LOG2[adjusted]);
    let order: Vec<(usize, usize)> = match class {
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
    };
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
    data.chunks_exact(2 * 1040)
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

impl Tile<'_> {
    fn sub(&self, plane: usize) -> (usize, usize) {
        if plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        }
    }
    /// Transform size of a chroma block.
    fn chroma_tx(&self) -> usize {
        let size = SUBSAMPLED_SIZE[self.b.mi.size as usize][self.s.sx][self.s.sy] as usize;
        let tx = MAX_TX[size] as usize;
        match (TX_WIDTH_LOG2[tx], TX_HEIGHT_LOG2[tx]) {
            (4, 6) => 9,
            (6, 4) => 10,
            (6, _) | (_, 6) => 3,
            _ => tx,
        }
    }
    /// Predict intra blocks and add the residual of all planes.
    pub fn residual(&mut self) {
        let b = &self.b;
        let size = b.mi.size as usize;
        let (row, col, w4, h4) = (b.row, b.col, b.w4, b.h4);
        let (inter, lossless, chroma) = (b.mi.inter, b.lossless, b.chroma);
        let chunk = if w4 > 16 || h4 > 16 {
            BLOCK_64X64
        } else {
            size
        };
        let uv = if lossless || !chroma {
            0
        } else {
            self.chroma_tx()
        };
        let mut luma = [0; 2];
        for cy in (0..h4).step_by(16) {
            for cx in (0..w4).step_by(16) {
                for plane in 0..1 + 2 * chroma as usize {
                    let (sx, sy) = self.sub(plane);
                    let area = SUBSAMPLED_SIZE[chunk][sx][sy] as usize;
                    let (w, h) = (MI_W[area] as usize, MI_H[area] as usize);
                    let x0 = (col + cx >> sx) * 4;
                    let y0 = (row + cy >> sy) * 4;
                    if inter && !lossless && plane == 0 {
                        self.transform_tree(x0, y0, w * 4, h * 4);
                        continue;
                    }
                    let tx = match (lossless, plane) {
                        (true, _) => 0,
                        (_, 0) => self.b.tx,
                        _ => uv,
                    };
                    let (tw, th) = (1 << TX_WIDTH_LOG2[tx] >> 2, 1 << TX_HEIGHT_LOG2[tx] >> 2);
                    for y in (0..h).step_by(th) {
                        for x in (0..w).step_by(tw) {
                            let first = [x + (cx >> sx) == 0, y + (cy >> sy) == 0];
                            self.transform_block(
                                plane,
                                x0 + x * 4,
                                y0 + y * 4,
                                tx,
                                first,
                                &mut luma,
                            );
                        }
                    }
                }
            }
        }
    }
    fn transform_tree(&mut self, x: usize, y: usize, w: usize, h: usize) {
        if x >= self.h.mi_cols * 4 || y >= self.h.mi_rows * 4 {
            return;
        }
        let tx = self.inter_tx[y / 4 * self.stride + x / 4] as usize;
        if w <= 1 << TX_WIDTH_LOG2[tx] && h <= 1 << TX_HEIGHT_LOG2[tx] {
            self.transform_block(0, x, y, tx_size(w, h), [false; 2], &mut [0; 2]);
            return;
        }
        let (pw, ph) = (
            if w >= h { w / 2 } else { w },
            if h >= w { h / 2 } else { h },
        );
        for dy in (0..h).step_by(ph) {
            for dx in (0..w).step_by(pw) {
                self.transform_tree(x + dx, y + dy, pw, ph);
            }
        }
    }
    /// `first` tells whether the block lies at the left and upper edges of the
    /// prediction block; `luma` receives the extent of decoded luma samples.
    fn transform_block(
        &mut self,
        plane: usize,
        x: usize,
        y: usize,
        tx: usize,
        first: [bool; 2],
        luma: &mut [usize; 2],
    ) {
        let (sx, sy) = self.sub(plane);
        if x >= self.h.mi_cols * 4 >> sx || y >= self.h.mi_rows * 4 >> sy {
            return;
        }
        let (w, h) = (1 << TX_WIDTH_LOG2[tx], 1 << TX_HEIGHT_LOG2[tx]);
        let b = &self.b;
        if !b.mi.inter {
            let place = Place {
                plane,
                x,
                y,
                w,
                h,
                left: !first[0] || if plane == 0 { b.left } else { b.left_uv },
                above: !first[1] || if plane == 0 { b.up } else { b.up_uv },
            };
            if b.palette(plane) {
                self.predict_palette(place);
            } else {
                let mode = if plane == 0 { b.mi.mode } else { b.mi.uv_mode };
                let from_luma = plane > 0 && mode == modes::CFL;
                self.predict_intra(place, if from_luma { modes::DC } else { mode });
                if from_luma {
                    self.predict_from_luma(place, *luma);
                }
            }
            if plane == 0 {
                *luma = [x + w, y + h];
            }
        }
        if !self.b.mi.skip {
            self.coefficients(plane, x, y, tx);
        }
        let (x4, y4, w4, h4) = (x / 4, y / 4, w / 4, h / 4);
        if plane < 2 {
            let map = &mut self.lf_tx[plane];
            for line in map[y4 * self.stride..].chunks_mut(self.stride).take(h4) {
                line[x4..(x4 + w4).min(self.stride)].fill(tx as u8);
            }
        }
        let mask = if self.s.sb128 { 31 } else { 15 };
        let (row, col) = (y4 & (mask >> sy), x4 & (mask >> sx));
        let bits = ((1u64 << w4) - 1) << (col + 1);
        for v in &mut self.t.decoded.0[plane][row + 1..][..h4] {
            *v |= bits;
        }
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
        let (sym, d) = (&mut self.sym, &mut self.cdf);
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
    fn coefficients(&mut self, plane: usize, x: usize, y: usize, tx: usize) {
        let (x4, y4) = (x / 4, y / 4);
        let (sx, sy) = self.sub(plane);
        let (w4, h4) = (1 << TX_WIDTH_LOG2[tx] >> 2, 1 << TX_HEIGHT_LOG2[tx] >> 2);
        let size_ctx = (TX_SQR[tx] + TX_SQR_UP[tx]).div_ceil(2) as usize;
        let kind = (plane > 0) as usize;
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
        let max = |v: &[u8]| v.iter().fold(0, |a, &b| a.max(b));
        let any = |v: &[u8]| v.iter().any(|&v| v != 0);
        let ctx = if plane == 0 {
            let (a, l) = (max(above), max(left));
            if (bw, bh) == (w4, h4) {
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
        } else {
            7 + (any(above) || any(above_dc)) as usize
                + (any(left) || any(left_dc)) as usize
                + 3 * (bw * bh > w4 * h4) as usize
        };
        let sign_sum: i32 = above_dc
            .iter()
            .chain(left_dc)
            .map(|&v| [0, -1, 1][v as usize % 3])
            .sum();
        let dc_ctx = match sign_sum.signum() {
            -1 => 1,
            v => 2 * v as usize,
        };
        let zero = self.sym.flag(&mut self.cdf.txb_skip[size_ctx][ctx]);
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
        let (level, category) = if zero {
            (0, 0)
        } else {
            self.read_levels(plane, x, y, tx, tx_type, [size_ctx, kind, dc_ctx])
        };
        self.t.above.level[plane][x4..x4 + w4].fill(level);
        self.t.above.dc[plane][x4..x4 + w4].fill(category);
        self.t.left.level[plane][ly..ly + h4].fill(level);
        self.t.left.dc[plane][ly..ly + h4].fill(category);
    }
    fn read_levels(
        &mut self,
        plane: usize,
        x: usize,
        y: usize,
        tx: usize,
        tx_type: u8,
        [size_ctx, kind, dc_ctx]: [usize; 3],
    ) -> (u8, u8) {
        let class = match tx_type {
            10 | 12 | 14 => VERTICAL,
            11 | 13 | 15 => HORIZONTAL,
            _ => CLASS_2D,
        };
        let scan = &SCANS[class][tx][..];
        let (sym, d) = (&mut self.sym, &mut self.cdf);
        let flat = (class != CLASS_2D) as usize;
        let point = 1 + match scan.len().ilog2() {
            4 => sym.read(&mut d.eob_pt_16[kind][flat]),
            5 => sym.read(&mut d.eob_pt_32[kind][flat]),
            6 => sym.read(&mut d.eob_pt_64[kind][flat]),
            7 => sym.read(&mut d.eob_pt_128[kind][flat]),
            8 => sym.read(&mut d.eob_pt_256[kind][flat]),
            9 => sym.read(&mut d.eob_pt_512[kind]),
            _ => sym.read(&mut d.eob_pt_1024[kind]),
        };
        let mut eob = point;
        if point > 2 {
            let bits = point - 2;
            eob = (1 << bits) + 1;
            if sym.flag(&mut d.eob_extra[size_ctx][kind][point - 3]) {
                eob += 1 << (bits - 1);
            }
            eob += sym.literal(bits - 1);
        }
        let eob = eob.min(scan.len());
        let scan = &scan[..eob];
        let t = &mut *self.t.coeffs;
        let last = match eob - 1 {
            0 => 0,
            c if c <= SCANS[class][tx].len() / 8 => 1,
            c if c <= SCANS[class][tx].len() / 4 => 2,
            _ => 3,
        };
        let eob_cdf = &mut d.coeff_base_eob[size_ctx][kind][last];
        let base = &mut d.coeff_base[size_ctx][kind];
        let br = &mut d.coeff_br[size_ctx.min(3)][kind];
        let levels = &mut t.levels;
        match class {
            CLASS_2D => read_magnitudes::<CLASS_2D>(sym, scan, levels, eob_cdf, base, br),
            HORIZONTAL => read_magnitudes::<HORIZONTAL>(sym, scan, levels, eob_cdf, base, br),
            _ => read_magnitudes::<VERTICAL>(sym, scan, levels, eob_cdf, base, br),
        }
        // Signs, large values and dequantisation.
        let h = self.h;
        let segment = self.b.mi.segment as usize;
        let q = h.segment_q(segment, self.q);
        let index = |delta: i32| (q as i32 + delta).clamp(0, 255) as usize;
        let depth = self.s.depth;
        let table = (depth - 8) / 2;
        let dc_q = DC_Q[table][index(h.delta_q[plane][0])] as u32;
        let ac_q = AC_Q[table][index(h.delta_q[plane][1])] as u32;
        let matrix = match h.qm {
            Some(level) if level[plane] < 15 && tx_type < IDTX && !self.b.lossless => {
                Some(&MATRICES[level[plane]][kind][tx][..])
            }
            _ => None,
        };
        let pixels = TX_WIDTH_LOG2[tx] + TX_HEIGHT_LOG2[tx];
        let shift = (pixels > 8) as u32 + (pixels > 10) as u32;
        let (low, high) = (-(1 << (7 + depth)), (1 << (7 + depth)) - 1);
        let mut total = 0u32;
        let mut category = 0;
        let mut row_max = 0;
        for (c, e) in scan.iter().enumerate() {
            let mut level = levels[e.level as usize] as u32;
            if level == 0 {
                continue;
            }
            let negative = if c == 0 {
                sym.flag(&mut d.dc_sign[kind][dc_ctx])
            } else {
                sym.bit() == 1
            };
            if level > 14 {
                let mut n = 0;
                while sym.bit() == 0 {
                    n += 1;
                    if n == 32 {
                        self.damaged = true;
                        break;
                    }
                }
                level = (((1u64 << n) | sym.literal(n) as u64) as u32).wrapping_add(14) & 0xfffff;
            }
            if c == 0 && level > 0 {
                category = if negative { 1 } else { 2 };
            }
            total = total.wrapping_add(level);
            row_max = row_max.max(e.level);
            let pos = e.pos as usize & 1023;
            let mut q = if c == 0 { dc_q } else { ac_q };
            if let Some(m) = matrix {
                q = (q * m[pos] as u32 + 16) >> 5;
            }
            let v = ((level.wrapping_mul(q) & 0xffffff) >> shift) as i32;
            t.values[pos] = if negative { -v } else { v }.clamp(low, high);
        }
        let rows = row_max as usize / ROW + 1;
        levels[..rows * ROW].fill(0);
        let p = &mut self.planes[plane];
        let stride = p.stride;
        let out = p.from(x, y);
        if self.b.lossless {
            transform::walsh(&mut t.values, out, stride, depth);
        } else {
            transform::inverse(&mut t.values, tx, tx_type, eob, rows, out, stride, depth);
        }
        (total.min(63) as u8, category)
    }
}

/// Read the part of all levels coded with adaptive symbols, last one first.
#[inline(always)]
fn read_magnitudes<const CLASS: usize>(
    sym: &mut super::symbol::Symbols,
    scan: &[Entry],
    levels: &mut [u8; ROW * ROW + 4],
    eob_cdf: &mut [u16; 4],
    base: &mut [[u16; 5]; 42],
    br: &mut [[u16; 5]; 21],
) {
    // Neighbours that select the contexts; the first three also the second.
    let near: [usize; 5] = match CLASS {
        CLASS_2D => [1, ROW, ROW + 1, 2, 2 * ROW],
        HORIZONTAL => [1, ROW, 2, 3, 4],
        _ => [1, ROW, 2 * ROW, 3 * ROW, 4 * ROW],
    };
    let mut first = true;
    for (c, e) in scan.iter().enumerate().rev() {
        let at = e.level as usize;
        let window: &[u8; 4 * ROW + 1] = levels[at..][..4 * ROW + 1].try_into().unwrap();
        let mut around = [0; 5];
        for (v, d) in around.iter_mut().zip(near) {
            *v = window[d];
        }
        let mut level = if first {
            first = false;
            1 + sym.read(eob_cdf)
        } else {
            let sum: u8 = around.iter().map(|&v| v.min(3)).sum();
            let ctx = if CLASS == CLASS_2D && c == 0 {
                0
            } else {
                (sum.div_ceil(2)).min(4) + e.base
            };
            sym.read(&mut base[ctx as usize])
        };
        if level > 2 {
            let sum = around[0] + around[1] + around[2];
            let cdf = &mut br[(sum.div_ceil(2).min(6) + e.br) as usize];
            for _ in 0..4 {
                let v = sym.read(cdf);
                level += v;
                if v < 3 {
                    break;
                }
            }
        }
        levels[at] = level as u8;
    }
}
const _: () = assert!(TX_64X64 == 4);
