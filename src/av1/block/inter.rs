//! Inter prediction modes, reference frames and motion vectors.

use super::*;

impl Tile<'_, '_> {
    pub(super) fn inter_frame_info(&mut self) {
        let h = self.h;
        self.inter_segment(true);
        self.read_skip_mode();
        if !self.b.mi.skip_mode {
            self.read_skip();
        }
        if !h.seg_pre_skip {
            self.inter_segment(false);
        }
        self.b.lossless = h.lossless[self.b.mi.segment as usize];
        self.read_cdef();
        self.read_block_deltas();
        self.b.mi.inter = self.read_is_inter();
        if self.b.mi.inter {
            self.inter_block_info();
        } else {
            let ctx = SIZE_GROUP[self.b.mi.size as usize] as usize;
            self.b.mi.mode = self.c.sym.read(&mut self.c.cdf.y_mode[ctx]) as u8;
            self.intra_info();
        }
    }

    fn read_skip_mode(&mut self) {
        let h = self.h;
        if let Some(refs) = h.skip_mode
            && [SEG_SKIP, SEG_REF, SEG_GLOBALMV]
                .iter()
                .all(|&f| self.feature(f).is_none())
            && self.b.w4.min(self.b.h4) >= 2
        {
            let ctx = self.above.is_some_and(|m| m.skip_mode) as usize
                + self.before.is_some_and(|m| m.skip_mode) as usize;
            if self.c.sym.flag(&mut self.c.cdf.skip_mode[ctx]) {
                self.b.mi.skip_mode = true;
                self.b.mi.skip = true;
                self.b.mi.refs = refs.map(|v| v as i8);
            }
        }
    }
    fn read_is_inter(&mut self) -> bool {
        let intra = |m: &Mi| m.refs[0] <= 0;
        if self.b.mi.skip_mode {
            true
        } else if let Some(r) = self.feature(SEG_REF) {
            r != 0
        } else if self.feature(SEG_GLOBALMV).is_some() {
            true
        } else {
            let ctx = match (&self.above, &self.before) {
                (Some(a), Some(l)) => match (intra(a), intra(l)) {
                    (true, true) => 3,
                    (false, false) => 0,
                    _ => 1,
                },
                (Some(m), None) | (None, Some(m)) => 2 * intra(m) as usize,
                _ => 0,
            };
            self.c.sym.flag(&mut self.c.cdf.is_inter[ctx])
        }
    }
    fn inter_block_info(&mut self) {
        if !self.b.mi.skip_mode {
            self.read_refs();
        }
        let refs = self.b.mi.refs;
        let compound = refs[1] > 0;
        let stack = self.find_mv_stack();
        let mode = self.inter_mode(&stack, compound);
        self.b.mi.mode = mode;
        let index = self.reference_index(&stack, mode);
        self.assign_mv(&stack, index);
        self.interintra();
        self.motion_mode();
        self.compound_type();

        self.interpolation(refs, mode, compound);
    }

    fn inter_mode(&mut self, stack: &Stack, compound: bool) -> u8 {
        let d = &mut self.c.cdf;
        if self.b.mi.skip_mode {
            NEAREST_NEAREST
        } else if self.h.seg[self.b.mi.segment as usize][SEG_SKIP].is_some()
            || self.h.seg[self.b.mi.segment as usize][SEG_GLOBALMV].is_some()
        {
            GLOBAL
        } else if compound {
            let ctx = COMPOUND_MODE_CTX_MAP[stack.ref_ctx >> 1][stack.new_ctx.min(4)] as usize;
            NEAREST_NEAREST + self.c.sym.read(&mut d.compound_mode[ctx]) as u8
        } else if !self.c.sym.flag(&mut d.new_mv[stack.new_ctx]) {
            NEW
        } else if !self.c.sym.flag(&mut d.zero_mv[stack.zero_ctx]) {
            GLOBAL
        } else if !self.c.sym.flag(&mut d.ref_mv[stack.ref_ctx]) {
            NEAREST
        } else {
            NEAR
        }
    }
    fn reference_index(&mut self, stack: &Stack, mode: u8) -> usize {
        let d = &mut self.c.cdf;
        let near = matches!(mode, NEAR | NEAR_NEAR | NEAR_NEW | NEW_NEAR);
        let mut index = near as usize;
        if near || matches!(mode, NEW | NEW_NEW) {
            let first = index;
            for i in first..first + 2 {
                if stack.count <= i + 1 {
                    continue;
                }
                if !self.c.sym.flag(&mut d.drl_mode[stack.drl_ctx(i)]) {
                    index = i;
                    break;
                }
                index = i + 1;
            }
        }
        index
    }
    fn filter_needed(&self, refs: [i8; 2], mode: u8) -> bool {
        let h = self.h;
        let large = self.b.w4.min(self.b.h4) >= 2;
        let kind = |i: usize| h.gm[refs[i].max(0) as usize].0;
        if self.b.mi.skip_mode || self.b.motion == Motion::Warped {
            false
        } else if large && mode == GLOBAL {
            kind(0) == 1
        } else if large && mode == GLOBAL_GLOBAL {
            kind(0) == 1 || kind(1) == 1
        } else {
            true
        }
    }
    fn interpolation(&mut self, refs: [i8; 2], mode: u8, compound: bool) {
        let h = self.h;
        self.b.mi.filter = [h.filter; 2];
        if h.filter == SWITCHABLE {
            self.b.mi.filter = [0; 2];
            if !self.filter_needed(refs, mode) {
                return;
            }
            let dual = self.s.dual_filter;
            for dir in 0..1 + dual as usize {
                let ctx = self.filter_context(refs[0], dir, compound);
                self.b.mi.filter[dir] = self.c.sym.read(&mut self.c.cdf.interp_filter[ctx]) as u8;
            }
            if !dual {
                self.b.mi.filter[1] = self.b.mi.filter[0];
            }
        }
    }

    fn filter_context(&self, reference: i8, dir: usize, compound: bool) -> usize {
        let kind = |m: &Option<Mi>| match m {
            Some(m) if m.refs.contains(&reference) => m.filter[dir],
            _ => 3,
        };
        let (l, a) = (kind(&self.before), kind(&self.above));
        (if l == a {
            l
        } else if l == 3 {
            a
        } else if a == 3 {
            l
        } else {
            3
        } as usize)
            + (dir * 2 + compound as usize) * 4
    }
    pub(super) fn interintra(&mut self) {
        let size = self.b.mi.size as usize;
        if self.b.mi.skip_mode
            || !self.s.interintra
            || self.b.mi.refs[1] > 0
            || !(BLOCK_8X8..=BLOCK_32X32).contains(&size)
        {
            return;
        }
        let ctx = SIZE_GROUP[size] as usize - 1;
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        if sym.flag(&mut d.inter_intra[ctx]) {
            let mode = sym.read(&mut d.inter_intra_mode[ctx]);
            self.b.interintra = Some([DC, V, H, SMOOTH][mode]);
            self.b.mi.refs[1] = 0;
            self.b.compound = Compound::Intra;
            if sym.flag(&mut d.wedge_inter_intra[size]) {
                self.b.wedge = sym.read(&mut d.wedge_index[size]);
                self.b.wedge_sign = 0;
                self.b.compound = Compound::Wedge;
            }
        }
    }
    fn fixed_motion(&self) -> bool {
        let h = self.h;
        let b = &self.b;
        let r = b.mi.refs[0] as usize;
        let global = matches!(b.mi.mode, GLOBAL | GLOBAL_GLOBAL);
        b.mi.skip_mode
            || !h.motion_switchable
            || b.w4.min(b.h4) < 2
            || !h.integer_mv && global && h.gm[r].0 > 1
            || b.mi.refs[1] >= 0
            || !self.overlappable()
    }
    fn motion_mode(&mut self) {
        let h = self.h;
        let b = &self.b;
        let r = b.mi.refs[0] as usize;
        if self.fixed_motion() {
            return;
        }
        let size = b.mi.size as usize;
        let (samples, count) = self.warp_samples();
        let scaled = !self.scales[r - 1].same();
        if h.integer_mv || count == 0 || !h.warped || scaled {
            if self.c.sym.flag(&mut self.c.cdf.use_obmc[size]) {
                self.b.motion = Motion::Overlapped;
            }
            return;
        }
        match self.c.sym.read(&mut self.c.cdf.motion_mode[size]) {
            0 => {}
            1 => self.b.motion = Motion::Overlapped,
            _ => {
                self.b.motion = Motion::Warped;
                self.b.warp = super::super::warp::estimate(&self.b, &samples[..count]);
            }
        }
    }

    fn compound_context(&self, used: fn(&Mi) -> bool, far: usize) -> usize {
        let neighbours = [self.above, self.before];
        neighbours
            .iter()
            .flatten()
            .map(|m| match m.refs {
                [_, 1..=7] => used(m) as usize,
                [7, _] => far,
                _ => 0,
            })
            .sum()
    }
    fn compound_type(&mut self) {
        self.b.mi.compound_idx = true;
        let refs = self.b.mi.refs;
        if self.b.mi.skip_mode || refs[1] <= 0 {
            return;
        }
        let size = self.b.mi.size as usize;
        let mut group = false;
        if self.s.masked {
            let ctx = self.compound_context(|m| m.group_idx, 3).min(5);
            group = self.c.sym.flag(&mut self.c.cdf.comp_group_idx[ctx]);
        }
        self.b.mi.group_idx = group;
        if !group {
            if self.s.jnt_comp {
                let equal =
                    self.distance[refs[0] as usize].abs() == self.distance[refs[1] as usize].abs();
                let ctx = self.compound_context(|m| m.compound_idx, 1) + equal as usize * 3;
                if !self.c.sym.flag(&mut self.c.cdf.compound_idx[ctx]) {
                    self.b.mi.compound_idx = false;
                    self.b.compound = Compound::Distance;
                }
            }
        } else {
            self.masked_compound(size);
        }
    }
    fn masked_compound(&mut self, size: usize) {
        if WEDGE_BITS[size] > 0 && !self.c.sym.flag(&mut self.c.cdf.compound_type[size]) {
            self.b.compound = Compound::Wedge;
            self.b.wedge = self.c.sym.read(&mut self.c.cdf.wedge_index[size]);
            self.b.wedge_sign = self.c.sym.bit();
        } else {
            self.b.compound = Compound::Difference;
            self.b.mask_inverse = self.c.sym.bit() == 1;
        }
    }
}
