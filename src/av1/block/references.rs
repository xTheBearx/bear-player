//! Decode single and compound reference indices and their contexts.
use super::*;

impl Tile<'_, '_> {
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
    pub(super) fn read_refs(&mut self) {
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
}
