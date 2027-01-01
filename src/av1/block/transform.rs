//! Block transform sizes and neighbour state.

use super::*;

impl Tile<'_, '_> {
    fn above_tx_width(&self, row: usize, col: usize) -> u8 {
        if row == self.b.row {
            if !self.b.up {
                return 64 / 4;
            }
            let m = self.at(row - 1, col);
            if m.skip && m.inter {
                return MI_W[m.size as usize];
            }
        }
        1 << (TX_WIDTH_LOG2[self.m.inter_tx[(row - 1) * self.m.stride + col] as usize] - 2)
    }
    fn left_tx_height(&self, row: usize, col: usize) -> u8 {
        if col == self.b.col {
            if !self.b.left {
                return 64 / 4;
            }
            let m = self.at(row, col - 1);
            if m.skip && m.inter {
                return MI_H[m.size as usize];
            }
        }
        1 << (TX_HEIGHT_LOG2[self.m.inter_tx[row * self.m.stride + col - 1] as usize] - 2)
    }
    fn fill_inter_tx(&mut self, row: usize, col: usize, (w, h): (usize, usize), tx: usize) {
        for r in row..(row + h).min(self.h.mi_rows) {
            self.m.inter_tx[r * self.m.stride + col..][..w].fill(tx as u8);
        }
    }
    pub(super) fn block_tx_size(&mut self) {
        let size = self.b.mi.size as usize;
        let (row, col, w4, h4) = (self.b.row, self.b.col, self.b.w4, self.b.h4);
        let largest = MAX_TX[size] as usize;
        let inter = self.b.mi.inter;
        let split = self.h.tx_select && size > 0 && !self.b.lossless;
        if split && inter && !self.b.mi.skip {
            self.inter_sizes(largest);
            return;
        }
        let tx = self.fixed_tx(largest, split, size);
        self.b.tx = tx;
        self.fill_inter_tx(row, col, (w4, h4), tx);
    }
    fn inter_sizes(&mut self, largest: usize) {
        let (row, col, w4, h4) = (self.b.row, self.b.col, self.b.w4, self.b.h4);
        let (w, h) = (
            1 << TX_WIDTH_LOG2[largest] >> 2,
            1 << TX_HEIGHT_LOG2[largest] >> 2,
        );
        for r in (row..row + h4).step_by(h) {
            for c in (col..col + w4).step_by(w) {
                self.var_tx_size(r, c, largest, 0);
            }
        }
    }
    fn fixed_tx(&mut self, largest: usize, split: bool, size: usize) -> usize {
        let (row, col) = (self.b.row, self.b.col);
        let inter = self.b.mi.inter;
        let mut tx = if self.b.lossless { 0 } else { largest };
        if split && !(self.b.mi.skip && inter) {
            let depth = self.transform_depth(row, col, largest, size);
            for _ in 0..depth {
                tx = SPLIT_TX[tx] as usize;
            }
        }
        tx
    }

    fn transform_depth(&mut self, row: usize, col: usize, largest: usize, size: usize) -> usize {
        let a = match self.above {
            Some(m) if m.inter => MI_W[m.size as usize],
            Some(_) => self.above_tx_width(row, col),
            None => 0,
        };
        let l = match self.before {
            Some(m) if m.inter => MI_H[m.size as usize],
            Some(_) => self.left_tx_height(row, col),
            None => 0,
        };
        let ctx = (a >= 1 << (TX_WIDTH_LOG2[largest] - 2)) as usize
            + (l >= 1 << (TX_HEIGHT_LOG2[largest] - 2)) as usize;
        match MAX_TX_DEPTH[size] {
            4 => self.c.sym.read(&mut self.c.cdf.tx_64x64[ctx]),
            3 => self.c.sym.read(&mut self.c.cdf.tx_32x32[ctx]),
            2 => self.c.sym.read(&mut self.c.cdf.tx_16x16[ctx]),
            _ => self.c.sym.read(&mut self.c.cdf.tx_8x8[ctx]),
        }
    }
    fn split_transform(
        &mut self,
        row: usize,
        col: usize,
        tx: usize,
        (w, h): (usize, usize),
    ) -> bool {
        let above = (self.above_tx_width(row, col) as usize) < w;
        let left = (self.left_tx_height(row, col) as usize) < h;
        let largest = self.b.w4.max(self.b.h4).min(16).ilog2() as usize;
        let ctx = (TX_SQR_UP[tx] as usize != largest) as usize * 3
            + (4 - largest) * 6
            + above as usize
            + left as usize;
        self.c.sym.flag(&mut self.c.cdf.txfm_split[ctx])
    }
    fn var_tx_size(&mut self, row: usize, col: usize, tx: usize, depth: usize) {
        if row >= self.h.mi_rows || col >= self.h.mi_cols {
            return;
        }
        let (w, h) = (
            1usize << TX_WIDTH_LOG2[tx] >> 2,
            1usize << TX_HEIGHT_LOG2[tx] >> 2,
        );
        let split = tx != 0 && depth < 2 && self.split_transform(row, col, tx, (w, h));
        if split {
            let sub = SPLIT_TX[tx] as usize;
            let (sw, sh) = (1 << TX_WIDTH_LOG2[sub] >> 2, 1 << TX_HEIGHT_LOG2[sub] >> 2);
            for r in (0..h).step_by(sh) {
                for c in (0..w).step_by(sw) {
                    self.var_tx_size(row + r, col + c, sub, depth + 1);
                }
            }
        } else {
            self.fill_inter_tx(row, col, (w, h), tx);
            self.b.tx = tx;
        }
    }
}
