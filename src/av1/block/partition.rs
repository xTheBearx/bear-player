//! Partition tree traversal, edge handling and neighbour updates.
use super::*;

impl Tile<'_, '_> {
    pub fn superblock(&mut self, row: usize, col: usize) -> Option<()> {
        let size = if self.s.sb128 {
            BLOCK_128X128
        } else {
            BLOCK_64X64
        };
        let n = MI_W[size] as usize;
        self.read_deltas = self.h.delta_q_res.is_some();
        let wide = self.m.stride.div_ceil(16);
        for r in 0..n / 16 {
            self.m.cdef[(row / 16 + r) * wide + col / 16..][..n / 16].fill(-1);
        }
        self.read_restoration(row, col, n);
        self.partition(row, col, size)
    }
    /// Whether the row was fine up to here.
    pub fn intact(&self) -> bool {
        !self.damaged && self.c.sym.intact()
    }
    fn partition(&mut self, r: usize, c: usize, size: usize) -> Option<()> {
        let h = self.h;
        if r >= h.mi_rows || c >= h.mi_cols {
            return Some(());
        }
        let n = MI_W[size] as usize;
        let half = n / 2;
        let (rows, cols) = (r + half < h.mi_rows, c + half < h.mi_cols);

        let kind = self.partition_kind(r, c, size, rows, cols);
        let sub = PARTITION_SUBSIZE[kind][size] as usize;
        let quarters = PARTITION_SUBSIZE[3][size] as usize;
        if sub > 21 || self.s.sx == 1 && self.s.sy == 0 && SUBSAMPLED_SIZE[sub][1][0] > 21 {
            return None;
        }
        let q = half / 2;
        match kind {
            0 => self.block(r, c, sub),
            1 => {
                self.block(r, c, sub)?;
                if rows {
                    self.block(r + half, c, sub)
                } else {
                    Some(())
                }
            }
            2 => {
                self.block(r, c, sub)?;
                if cols {
                    self.block(r, c + half, sub)
                } else {
                    Some(())
                }
            }
            3 => {
                self.partition(r, c, sub)?;
                self.partition(r, c + half, sub)?;
                self.partition(r + half, c, sub)?;
                self.partition(r + half, c + half, sub)
            }
            4 => {
                self.block(r, c, quarters)?;
                self.block(r, c + half, quarters)?;
                self.block(r + half, c, sub)
            }
            5 => {
                self.block(r, c, sub)?;
                self.block(r + half, c, quarters)?;
                self.block(r + half, c + half, quarters)
            }
            6 => {
                self.block(r, c, quarters)?;
                self.block(r + half, c, quarters)?;
                self.block(r, c + half, sub)
            }
            7 => {
                self.block(r, c, sub)?;
                self.block(r, c + half, quarters)?;
                self.block(r + half, c + half, quarters)
            }
            8 => (0..4)
                .take_while(|i| r + q * i < h.mi_rows)
                .try_for_each(|i| self.block(r + q * i, c, sub)),
            _ => (0..4)
                .take_while(|i| c + q * i < h.mi_cols)
                .try_for_each(|i| self.block(r, c + q * i, sub)),
        }
    }

    fn partition_kind(&mut self, r: usize, c: usize, size: usize, rows: bool, cols: bool) -> usize {
        if size < BLOCK_8X8 {
            0
        } else if !rows && !cols {
            3
        } else {
            let bsl = MI_WIDTH_LOG2[size];
            let up = r > self.c.area.top && MI_WIDTH_LOG2[self.at(r - 1, c).size as usize] < bsl;
            let left =
                c > self.c.area.left && MI_HEIGHT_LOG2[self.at(r, c - 1).size as usize] < bsl;
            let ctx = left as usize * 2 + up as usize;
            let d = &mut self.c.cdf;
            if rows && cols {
                match bsl {
                    1 => self.c.sym.read(&mut d.partition_w8[ctx]),
                    2 => self.c.sym.read(&mut d.partition_w16[ctx]),
                    3 => self.c.sym.read(&mut d.partition_w32[ctx]),
                    4 => self.c.sym.read(&mut d.partition_w64[ctx]),
                    _ => self.c.sym.read(&mut d.partition_w128[ctx]),
                }
            } else {
                self.edge_partition(cols, bsl, ctx)
            }
        }
    }
    fn edge_partition(&mut self, cols: bool, bsl: u8, ctx: usize) -> usize {
        let d = &self.c.cdf;
        let p: &[u16] = match bsl {
            1 => &d.partition_w8[ctx],
            2 => &d.partition_w16[ctx],
            3 => &d.partition_w32[ctx],
            4 => &d.partition_w64[ctx],
            _ => &d.partition_w128[ctx],
        };
        // Partitions that also divide the missing direction.
        let split: &[usize] = match (cols, bsl) {
            (true, 1) | (false, 1) => &[3],
            (true, 5) => &[2, 3, 4, 6, 7],
            (true, _) => &[2, 3, 4, 6, 7, 9],
            (false, 5) => &[1, 3, 4, 5, 6],
            (false, _) => &[1, 3, 4, 5, 6, 8],
        };
        let sum: u16 = split.iter().map(|&i| p[i] - p[i - 1]).sum();
        let split = self.c.sym.flag(&mut [32768 - sum, 32768, 0]);
        if split { 3 } else { 2 - cols as usize }
    }

    fn init_block(&mut self, row: usize, col: usize, size: usize) {
        let (w4, h4) = (MI_W[size] as usize, MI_H[size] as usize);
        let (sx, sy) = (self.s.sx, self.s.sy);
        let b = &mut self.b;
        (b.row, b.col, b.w4, b.h4) = (row, col, w4, h4);
        b.mi = Mi {
            size: size as u8,
            refs: [0, -1],
            ..Mi::EMPTY
        };
        b.chroma = !self.s.mono
            && !(h4 == 1 && sy == 1 && row & 1 == 0 || w4 == 1 && sx == 1 && col & 1 == 0);
        b.up = row > self.c.area.top;
        b.left = col > self.c.area.left;
        // Chroma of narrow blocks also covers the luma blocks before them.
        b.up_uv = b.chroma && row - (sy == 1 && h4 == 1) as usize > self.c.area.top;
        b.left_uv = b.chroma && col - (sx == 1 && w4 == 1) as usize > self.c.area.left;
        b.angle = [0; 2];
        b.filter_intra = None;
        b.interintra = None;
        b.compound = Compound::Average;
        b.motion = Motion::Simple;
        b.warp = None;
        b.intrabc = false;
        self.above = self.b.up.then(|| *self.at(row - 1, col));
        self.before = self.b.left.then(|| *self.at(row, col - 1));
    }
    fn block(&mut self, row: usize, col: usize, size: usize) -> Option<()> {
        self.init_block(row, col, size);
        let (w4, h4) = (self.b.w4, self.b.h4);
        if self.h.intra {
            self.intra_frame_info();
        } else {
            self.inter_frame_info();
        }
        self.palette_tokens();
        self.block_tx_size();
        if self.b.mi.skip {
            self.reset_contexts();
        }
        self.b.mi.delta_lf = self.c.delta_lf;
        for r in row..(row + h4).min(self.h.mi_rows) {
            self.m.mi[r * self.m.stride + col..][..w4].fill(self.b.mi);
        }
        if self.h.screen {
            for p in 0..2 {
                if self.b.mi.palette[p] > 0 {
                    let colors = self.t.colors[p];
                    self.t.above.colors[p][col..col + w4].fill(colors);
                    for r in 0..h4 {
                        self.t.left.colors[p][(row + r) & 31] = colors;
                    }
                }
            }
        }
        self.t.log.add(&self.b);
        for p in 0..2 {
            if self.b.mi.palette[p] > 0 {
                let size = self.b.palette_area(self.s, p);
                let colors = [0..1, 1..3][p].clone();
                let t = &mut *self.t;
                t.log.add_palette(&t.colors[colors], &t.color_map[p], size);
            }
        }
        if !self.b.mi.skip {
            self.residual();
        }
        Some(())
    }
    fn reset_contexts(&mut self) {
        let b = &self.b;
        for plane in 0..1 + 2 * b.chroma as usize {
            let (sx, sy) = if plane > 0 {
                (self.s.sx, self.s.sy)
            } else {
                (0, 0)
            };
            let span = |at: usize, n: usize, s: usize| at >> s..(at >> s) + ((n + s) >> s);
            for v in [&mut self.t.above.level[plane], &mut self.t.above.dc[plane]] {
                v[span(b.col, b.w4, sx)].fill(0);
            }
            for v in [&mut self.t.left.level[plane], &mut self.t.left.dc[plane]] {
                v[span(b.row & 31, b.h4, sy)].fill(0);
            }
        }
    }
}
