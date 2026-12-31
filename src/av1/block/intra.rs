//! Intra modes, segmentation, skip flags and block deltas.

use super::*;

impl Tile<'_, '_> {
    pub(super) fn intra_frame_info(&mut self) {
        if self.h.seg_pre_skip {
            self.intra_segment();
        }
        self.read_skip();
        if !self.h.seg_pre_skip {
            self.intra_segment();
        }
        self.b.lossless = self.h.lossless[self.b.mi.segment as usize];
        self.read_cdef();
        self.read_block_deltas();
        if self.h.intrabc && self.c.sym.flag(&mut self.c.cdf.intrabc) {
            self.b.intrabc = true;
            self.b.mi.inter = true;
            self.b.mi.filter = [3; 2];
            let stack = self.find_mv_stack();
            self.assign_mv(&stack, 0);
            return;
        }
        let ctx = |m: &Option<Mi>| INTRA_MODE_CONTEXT[m.map_or(0, |m| m.mode as usize).min(12)];
        let (a, l) = (ctx(&self.above), ctx(&self.before));
        self.b.mi.mode =
            self.c
                .sym
                .read(&mut self.c.cdf.intra_frame_y_mode[a as usize][l as usize]) as u8;
        self.intra_info();
    }
    /// Intra information following the luma mode.
    pub(super) fn intra_info(&mut self) {
        let size = self.b.mi.size as usize;
        let mode = self.b.mi.mode;
        let angles = size >= BLOCK_8X8;
        if angles && directional(mode) {
            self.b.angle[0] =
                self.c
                    .sym
                    .read(&mut self.c.cdf.angle_delta[mode as usize - 1]) as i32
                    - 3;
        }
        let largest = self.b.w4.max(self.b.h4);
        if self.b.chroma {
            self.chroma_mode(size, mode, largest, angles);
        }
        if angles && largest <= 16 && self.h.screen {
            self.palette_info();
        }
        self.read_intra_filter(mode, size, largest);
    }
    fn read_intra_filter(&mut self, mode: u8, size: usize, largest: usize) {
        if self.s.filter_intra
            && mode == DC
            && self.b.mi.palette[0] == 0
            && largest <= 8
            && self.c.sym.flag(&mut self.c.cdf.filter_intra[size])
        {
            self.b.filter_intra = Some(self.c.sym.read(&mut self.c.cdf.filter_intra_mode));
        }
    }
    fn chroma_mode(&mut self, size: usize, mode: u8, largest: usize, angles: bool) {
        let cfl = if self.b.lossless {
            SUBSAMPLED_SIZE[size][self.s.sx][self.s.sy] == 0
        } else {
            largest <= 8
        };
        let uv = if cfl {
            self.c
                .sym
                .read(&mut self.c.cdf.uv_mode_cfl_allowed[mode as usize])
        } else {
            self.c
                .sym
                .read(&mut self.c.cdf.uv_mode_cfl_not_allowed[mode as usize])
        } as u8;
        self.b.mi.uv_mode = uv;
        if uv == CFL {
            self.cfl_alpha();
        }
        if angles && directional(uv) {
            self.b.angle[1] =
                self.c
                    .sym
                    .read(&mut self.c.cdf.angle_delta[uv as usize - 1]) as i32
                    - 3;
        }
    }
    fn cfl_alpha(&mut self) {
        let signs = self.c.sym.read(&mut self.c.cdf.cfl_sign) + 1;
        let (u, v) = (signs / 3, signs % 3);
        self.b.cfl = [0; 2];
        for (i, sign, other) in [(0, u, v), (1, v, u)] {
            if sign > 0 {
                let ctx = (sign - 1) * 3 + other;
                let a = 1 + self.c.sym.read(&mut self.c.cdf.cfl_alpha[ctx]) as i32;
                self.b.cfl[i] = if sign == 1 { -a } else { a };
            }
        }
    }
    fn intra_segment(&mut self) {
        if self.h.seg_enabled {
            self.read_segment();
        }
    }
    fn segment_prediction(&self) -> (u8, usize) {
        let b = &self.b;
        let (u, l) = (
            self.above.map(|m| m.segment),
            self.before.map(|m| m.segment),
        );
        let ul = (b.up && b.left).then(|| self.at(b.row - 1, b.col - 1).segment);
        segment_context(u, l, ul)
    }
    fn read_segment(&mut self) {
        let (pred, ctx) = self.segment_prediction();
        self.b.mi.segment = if self.b.mi.skip {
            pred
        } else {
            let v = self.c.sym.read(&mut self.c.cdf.segment_id[ctx]);
            let last = self.h.last_segment;
            deinterleave(v, pred as usize, last + 1).min(last) as u8
        };
    }
    fn predicted_segment(&self) -> u8 {
        let h = self.h;
        let b = &self.b;
        let (row, col, w4, h4) = (b.row, b.col, b.w4, b.h4);
        self.previous_segments.map_or(0, |map| {
            let w = w4.min(h.mi_cols - col);
            (row..(row + h4).min(h.mi_rows))
                .flat_map(|r| &map[r * h.mi_cols + col..][..w])
                .fold(7, |a, &b| a.min(b))
        })
    }
    pub(super) fn inter_segment(&mut self, pre_skip: bool) {
        let h = self.h;
        if !h.seg_enabled {
            return;
        }
        let predicted = self.predicted_segment();
        if !h.seg_update_map {
            self.b.mi.segment = predicted;
            return;
        }
        if pre_skip && !h.seg_pre_skip {
            self.b.mi.segment = 0;
            return;
        }
        self.update_segment(pre_skip, predicted);
    }

    fn update_segment(&mut self, pre_skip: bool, predicted: u8) {
        let h = self.h;
        let b = &self.b;
        let (row, col, w4, h4) = (b.row, b.col, b.w4, b.h4);
        let mut known = false;
        if !pre_skip && self.b.mi.skip {
            self.read_segment();
        } else if h.seg_temporal {
            let ctx =
                self.t.left.predicted[row & 31] as usize + self.t.above.predicted[col] as usize;
            known = self.c.sym.flag(&mut self.c.cdf.segment_id_predicted[ctx]);
            if known {
                self.b.mi.segment = predicted;
            } else {
                self.read_segment();
            }
        } else {
            self.read_segment();
            return;
        }
        self.t.above.predicted[col..col + w4].fill(known);
        self.t.left.predicted[row & 31..(row & 31) + h4].fill(known);
    }
    pub(super) fn feature(&self, f: usize) -> Option<i16> {
        self.h.seg[self.b.mi.segment as usize][f]
    }
    pub(super) fn read_skip(&mut self) {
        self.b.mi.skip = if self.h.seg_pre_skip && self.feature(SEG_SKIP).is_some() {
            true
        } else {
            let ctx = self.above.is_some_and(|m| m.skip) as usize
                + self.before.is_some_and(|m| m.skip) as usize;
            self.c.sym.flag(&mut self.c.cdf.skip[ctx])
        };
    }
    pub(super) fn read_cdef(&mut self) {
        if self.b.mi.skip || !self.h.cdef {
            return;
        }
        let wide = self.m.stride.div_ceil(16);
        let at = (self.b.row / 16) * wide + self.b.col / 16;
        if self.m.cdef[at] == -1 {
            let v = self.c.sym.literal(self.h.cdef_bits) as i8;
            for r in 0..self.b.h4.div_ceil(16) {
                for c in 0..self.b.w4.div_ceil(16) {
                    self.m.cdef[at + r * wide + c] = v;
                }
            }
        }
    }
    /// A signed change coded as a small symbol with an escape.
    fn delta(sym: &mut Symbols, cdf: &mut [u16; 5]) -> i32 {
        let mut v = sym.read(cdf) as i32;
        if v == 3 {
            let n = sym.literal(3) + 1;
            v = sym.literal(n) as i32 + (1 << n) + 1;
        }
        if v > 0 && sym.bit() == 1 { -v } else { v }
    }
    /// Quantiser and loop filter changes, read once in a superblock.
    pub(super) fn read_block_deltas(&mut self) {
        let whole = if self.s.sb128 {
            BLOCK_128X128
        } else {
            BLOCK_64X64
        };
        let read = std::mem::take(&mut self.read_deltas);
        if self.b.mi.size as usize == whole && self.b.mi.skip || !read {
            return;
        }
        let d = Self::delta(&mut self.c.sym, &mut self.c.cdf.delta_q);
        if d != 0 {
            let d = d << self.h.delta_q_res.unwrap_or(0);
            self.c.q = (self.c.q as i32 + d).clamp(1, 255) as usize;
        }
        if let Some(shift) = self.h.delta_lf_res {
            self.filter_deltas(shift);
        }
    }
    fn filter_deltas(&mut self, shift: usize) {
        let multi = self.h.delta_lf_multi;
        let n = match (multi, self.s.mono) {
            (false, _) => 1,
            (true, true) => 2,
            (true, false) => 4,
        };
        for i in 0..n {
            let cdf = if multi {
                &mut self.c.cdf.delta_lf_multi[i]
            } else {
                &mut self.c.cdf.delta_lf
            };
            let d = Self::delta(&mut self.c.sym, cdf) << shift;
            self.c.delta_lf[i] = (self.c.delta_lf[i] as i32 + d).clamp(-63, 63) as i8;
        }
    }
}

fn segment_context(u: Option<u8>, l: Option<u8>, ul: Option<u8>) -> (u8, usize) {
    let pred = match (u, l) {
        (None, l) => l.unwrap_or(0),
        (Some(u), None) => u,
        (Some(u), Some(l)) => {
            if ul == Some(u) {
                u
            } else {
                l
            }
        }
    };
    let ctx = if ul.is_none() {
        0
    } else if ul == u && ul == l {
        2
    } else {
        (ul == u || ul == l || u == l) as usize
    };
    (pred, ctx)
}

#[test]
fn segment_prediction_distinguishes_agreement_from_missing_neighbors() {
    assert_eq!(segment_context(None, None, None), (0, 0));
    assert_eq!(segment_context(Some(1), None, None), (1, 0));
    assert_eq!(segment_context(Some(1), Some(2), Some(3)), (2, 0));
    assert_eq!(segment_context(Some(1), Some(2), Some(1)), (1, 1));
    assert_eq!(segment_context(Some(2), Some(2), Some(2)), (2, 2));
}
