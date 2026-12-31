//! Inter prediction modes, reference frames and motion vectors.

use super::*;

impl Tile<'_, '_> {
    pub(super) fn inter_frame_info(&mut self) {
        let h = self.h;
        self.inter_segment(true);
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
        if !self.b.mi.skip_mode {
            self.read_skip();
        }
        if !h.seg_pre_skip {
            self.inter_segment(false);
        }
        self.b.lossless = h.lossless[self.b.mi.segment as usize];
        self.read_cdef();
        self.read_block_deltas();
        let intra = |m: &Mi| m.refs[0] <= 0;
        self.b.mi.inter = if self.b.mi.skip_mode {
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
        };
        if self.b.mi.inter {
            self.inter_block_info();
        } else {
            let ctx = SIZE_GROUP[self.b.mi.size as usize] as usize;
            self.b.mi.mode = self.c.sym.read(&mut self.c.cdf.y_mode[ctx]) as u8;
            self.intra_info();
        }
    }
    fn inter_block_info(&mut self) {
        let h = self.h;
        if !self.b.mi.skip_mode {
            self.read_refs();
        }
        let refs = self.b.mi.refs;
        let compound = refs[1] > 0;
        let stack = self.find_mv_stack();
        let d = &mut self.c.cdf;
        let mode = if self.b.mi.skip_mode {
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
        };
        self.b.mi.mode = mode;
        let near = matches!(mode, NEAR | NEAR_NEAR | NEAR_NEW | NEW_NEAR);
        let mut index = near as usize;
        if near || matches!(mode, NEW | NEW_NEW) {
            let first = index;
            for i in first..first + 2 {
                if stack.count > i + 1 {
                    if !self.c.sym.flag(&mut d.drl_mode[stack.drl_ctx(i)]) {
                        index = i;
                        break;
                    }
                    index = i + 1;
                }
            }
        }
        self.assign_mv(&stack, index);
        self.interintra();
        self.motion_mode();
        self.compound_type();
        self.b.mi.filter = [h.filter; 2];
        if h.filter == SWITCHABLE {
            self.b.mi.filter = [0; 2];
            let large = self.b.w4.min(self.b.h4) >= 2;
            let kind = |i: usize| h.gm[refs[i].max(0) as usize].0;
            let needed = if self.b.mi.skip_mode || self.b.motion == Motion::Warped {
                false
            } else if large && mode == GLOBAL {
                kind(0) == 1
            } else if large && mode == GLOBAL_GLOBAL {
                kind(0) == 1 || kind(1) == 1
            } else {
                true
            };
            if needed {
                let dual = self.s.dual_filter;
                for dir in 0..1 + dual as usize {
                    let kind = |m: &Option<Mi>| match m {
                        Some(m) if m.refs.contains(&refs[0]) => m.filter[dir],
                        _ => 3,
                    };
                    let (l, a) = (kind(&self.before), kind(&self.above));
                    let ctx = if l == a {
                        l
                    } else if l == 3 {
                        a
                    } else if a == 3 {
                        l
                    } else {
                        3
                    } as usize
                        + (dir * 2 + compound as usize) * 4;
                    self.b.mi.filter[dir] =
                        self.c.sym.read(&mut self.c.cdf.interp_filter[ctx]) as u8;
                }
                if !dual {
                    self.b.mi.filter[1] = self.b.mi.filter[0];
                }
            }
        }
    }
    /// How often neighbours use each reference.
    fn ref_counts(&self) -> [u8; 8] {
        let mut n = [0; 8];
        for m in [&self.above, &self.before].into_iter().flatten() {
            for r in m.refs {
                if r > 0 {
                    n[r as usize] += 1;
                }
            }
        }
        n
    }
    fn read_refs(&mut self) {
        if let Some(r) = self.feature(SEG_REF) {
            self.b.mi.refs = [r as i8, -1];
            return;
        }
        if self.feature(SEG_SKIP).is_some() || self.feature(SEG_GLOBALMV).is_some() {
            self.b.mi.refs = [1, -1];
            return;
        }
        let n = self.ref_counts();
        // Less, equal and greater become contexts 0, 1 and 2.
        let ctx = |a: &[usize], b: &[usize]| {
            let sum = |v: &[usize]| v.iter().map(|&i| n[i]).sum::<u8>();
            (sum(a).cmp(&sum(b)) as i8 + 1) as usize
        };
        let direction = ctx(&[1, 2, 3, 4], &[5, 6, 7]);
        let last_pair = ctx(&[1, 2], &[3, 4]);
        let last = ctx(&[1], &[2]);
        let gold = ctx(&[3], &[4]);
        let back_pair = ctx(&[5, 6], &[7]);
        let back = ctx(&[5], &[6]);
        let compound = self.h.reference_select && self.b.w4.min(self.b.h4) >= 2 && {
            let c = self.comp_mode_ctx();
            self.c.sym.flag(&mut self.c.cdf.comp_mode[c])
        };
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        if !compound {
            let c = &mut d.single_ref;
            let r = if sym.flag(&mut c[direction][0]) {
                if sym.flag(&mut c[back_pair][1]) {
                    7
                } else {
                    5 + sym.flag(&mut c[back][5]) as i8
                }
            } else if sym.flag(&mut c[last_pair][2]) {
                3 + sym.flag(&mut c[gold][4]) as i8
            } else {
                1 + sym.flag(&mut c[last][3]) as i8
            };
            self.b.mi.refs = [r, -1];
            return;
        }
        let kind = self.comp_ref_type_ctx();
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        self.b.mi.refs = if !sym.flag(&mut d.comp_ref_type[kind]) {
            let c = &mut d.uni_comp_ref;
            let middle = ctx(&[2], &[3, 4]);
            if sym.flag(&mut c[direction][0]) {
                [5, 7]
            } else if !sym.flag(&mut c[middle][1]) {
                [1, 2]
            } else {
                [1, 3 + sym.flag(&mut c[gold][2]) as i8]
            }
        } else {
            let c = &mut d.comp_ref;
            let a = if sym.flag(&mut c[last_pair][0]) {
                3 + sym.flag(&mut c[gold][2]) as i8
            } else {
                1 + sym.flag(&mut c[last][1]) as i8
            };
            let c = &mut d.comp_bwd_ref;
            let b = if sym.flag(&mut c[back_pair][0]) {
                7
            } else {
                5 + sym.flag(&mut c[back][1]) as i8
            };
            [a, b]
        };
    }
    fn comp_mode_ctx(&self) -> usize {
        let single = |m: &Mi| m.refs[1] <= 0;
        match (&self.above, &self.before) {
            (Some(a), Some(l)) => match (single(a), single(l)) {
                (true, true) => (backward(a.refs[0]) ^ backward(l.refs[0])) as usize,
                (true, false) => 2 + (backward(a.refs[0]) || a.refs[0] <= 0) as usize,
                (false, true) => 2 + (backward(l.refs[0]) || l.refs[0] <= 0) as usize,
                _ => 4,
            },
            (Some(m), None) | (None, Some(m)) => {
                if single(m) {
                    backward(m.refs[0]) as usize
                } else {
                    3
                }
            }
            _ => 1,
        }
    }
    fn comp_ref_type_ctx(&self) -> usize {
        let same = |a: i8, b: i8| backward(a) == backward(b);
        let both = |m: &Mi| m.refs[0] > 0 && m.refs[1] > 0;
        let uni = |m: &Mi| both(m) && same(m.refs[0], m.refs[1]);
        match (&self.above, &self.before) {
            (Some(a), Some(l)) if a.refs[0] > 0 && l.refs[0] > 0 => {
                let samedir = same(a.refs[0], l.refs[0]) as usize;
                match (both(a), both(l)) {
                    (false, false) => 1 + 2 * samedir,
                    (true, true) => match (uni(a), uni(l)) {
                        (false, false) => 0,
                        (true, true) => 3 + ((a.refs[0] == 5) == (l.refs[0] == 5)) as usize,
                        _ => 2,
                    },
                    _ => {
                        if uni(a) || uni(l) {
                            3 + samedir
                        } else {
                            1
                        }
                    }
                }
            }
            (Some(a), Some(l)) => {
                if both(a) || both(l) {
                    1 + 2 * (uni(a) || uni(l)) as usize
                } else {
                    2
                }
            }
            (Some(m), None) | (None, Some(m)) if both(m) => 4 * uni(m) as usize,
            _ => 2,
        }
    }
    pub(super) fn assign_mv(&mut self, stack: &Stack, index: usize) {
        if self.b.intrabc {
            let mut pred = stack.mv[0][0];
            if pred == Mv::default() {
                pred = stack.mv[1][0];
            }
            if pred == Mv::default() {
                let n = if self.s.sb128 { 32 } else { 16 };
                if self.b.row < n + self.c.area.top {
                    pred.x = -((n * 4 + 256) as i16 * 8);
                } else {
                    pred.y = -(n as i16 * 32);
                }
            }
            self.b.mi.mv[0] = self.read_mv(pred, 1);
            return;
        }
        for i in 0..1 + (self.b.mi.refs[1] > 0) as usize {
            self.b.mi.mv[i] = match list_mode(self.b.mi.mode, i) {
                GLOBAL => stack.global[i],
                NEAREST => stack.mv[0][i],
                NEW => {
                    let at = if stack.count <= 1 { 0 } else { index };
                    self.read_mv(stack.mv[at][i], 0)
                }
                _ => stack.mv[index][i],
            };
        }
    }
    fn read_mv(&mut self, pred: Mv, ctx: usize) -> Mv {
        let joint = self.c.sym.read(&mut self.c.cdf.mv[ctx].joint);
        let mut v = [pred.y as i32, pred.x as i32];
        if joint & 2 != 0 {
            v[0] += self.mv_component(ctx, 0);
        }
        if joint & 1 != 0 {
            v[1] += self.mv_component(ctx, 1);
        }
        if v.iter().any(|v| v.abs() >= 1 << 14) {
            self.damaged = true;
            return Mv::default();
        }
        Mv {
            y: v[0] as i16,
            x: v[1] as i16,
        }
    }
    fn mv_component(&mut self, ctx: usize, comp: usize) -> i32 {
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf.mv[ctx]);
        let (integer, precise) = (self.h.integer_mv, self.h.high_precision);
        let negative = sym.flag(&mut d.sign[comp]);
        let class = sym.read(&mut d.class[comp]);
        let (mut fr, mut hp) = (3, 1);
        let mag = if class == 0 {
            let bit = sym.flag(&mut d.class0_bit[comp]) as usize;
            if !integer {
                fr = sym.read(&mut d.class0_fr[comp][bit]);
            }
            if precise {
                hp = sym.flag(&mut d.class0_hp[comp]) as usize;
            }
            bit << 3
        } else {
            let mut v = 0;
            for i in 0..class {
                v |= (sym.flag(&mut d.bit[comp][i]) as usize) << i;
            }
            if !integer {
                fr = sym.read(&mut d.fr[comp]);
            }
            if precise {
                hp = sym.flag(&mut d.hp[comp]) as usize;
            }
            (2 << (class + 2)) + (v << 3)
        };
        let mag = ((mag | fr << 1 | hp) + 1) as i32;
        if negative { -mag } else { mag }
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
    fn motion_mode(&mut self) {
        let h = self.h;
        let b = &self.b;
        let r = b.mi.refs[0] as usize;
        let global = matches!(b.mi.mode, GLOBAL | GLOBAL_GLOBAL);
        if b.mi.skip_mode
            || !h.motion_switchable
            || b.w4.min(b.h4) < 2
            || !h.integer_mv && global && h.gm[r].0 > 1
            || b.mi.refs[1] >= 0
            || !self.overlappable()
        {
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
    fn compound_type(&mut self) {
        self.b.mi.compound_idx = true;
        let refs = self.b.mi.refs;
        if self.b.mi.skip_mode || refs[1] <= 0 {
            return;
        }
        let size = self.b.mi.size as usize;
        let neighbours = [self.above, self.before];
        let ctx = |used: fn(&Mi) -> bool, far: usize| -> usize {
            neighbours
                .iter()
                .flatten()
                .map(|m| match m.refs {
                    [_, 1..=7] => used(m) as usize,
                    [7, _] => far,
                    _ => 0,
                })
                .sum()
        };
        let mut group = false;
        if self.s.masked {
            let ctx = ctx(|m| m.group_idx, 3).min(5);
            group = self.c.sym.flag(&mut self.c.cdf.comp_group_idx[ctx]);
        }
        self.b.mi.group_idx = group;
        if !group {
            if self.s.jnt_comp {
                let equal =
                    self.distance[refs[0] as usize].abs() == self.distance[refs[1] as usize].abs();
                let ctx = ctx(|m| m.compound_idx, 1) + equal as usize * 3;
                if !self.c.sym.flag(&mut self.c.cdf.compound_idx[ctx]) {
                    self.b.mi.compound_idx = false;
                    self.b.compound = Compound::Distance;
                }
            }
        } else if WEDGE_BITS[size] > 0 && !self.c.sym.flag(&mut self.c.cdf.compound_type[size]) {
            self.b.compound = Compound::Wedge;
            self.b.wedge = self.c.sym.read(&mut self.c.cdf.wedge_index[size]);
            self.b.wedge_sign = self.c.sym.bit();
        } else {
            self.b.compound = Compound::Difference;
            self.b.mask_inverse = self.c.sym.bit() == 1;
        }
    }
}
