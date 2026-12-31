//! Decode single and compound reference indices and their contexts.
use super::*;

struct Contexts {
    direction: usize,
    last_pair: usize,
    last: usize,
    gold: usize,
    back_pair: usize,
    back: usize,
    middle: usize,
}
impl Contexts {
    fn new(n: [u8; 8]) -> Self {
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
        let middle = ctx(&[2], &[3, 4]);
        Self {
            direction,
            last_pair,
            last,
            gold,
            back_pair,
            back,
            middle,
        }
    }
}
fn both(m: &Mi) -> bool {
    m.refs[0] > 0 && m.refs[1] > 0
}
fn uni(m: &Mi) -> bool {
    both(m) && backward(m.refs[0]) == backward(m.refs[1])
}
fn pair_context(a: &Mi, l: &Mi) -> usize {
    let samedir = (backward(a.refs[0]) == backward(l.refs[0])) as usize;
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
        let ctx = Contexts::new(self.ref_counts());
        let compound = self.h.reference_select && self.b.w4.min(self.b.h4) >= 2 && {
            let c = self.comp_mode_ctx();
            self.c.sym.flag(&mut self.c.cdf.comp_mode[c])
        };
        self.b.mi.refs = if compound {
            self.read_compound(ctx)
        } else {
            [self.read_single(ctx), -1]
        };
    }
    fn read_single(&mut self, ctx: Contexts) -> i8 {
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        let c = &mut d.single_ref;
        if sym.flag(&mut c[ctx.direction][0]) {
            if sym.flag(&mut c[ctx.back_pair][1]) {
                7
            } else {
                5 + sym.flag(&mut c[ctx.back][5]) as i8
            }
        } else if sym.flag(&mut c[ctx.last_pair][2]) {
            3 + sym.flag(&mut c[ctx.gold][4]) as i8
        } else {
            1 + sym.flag(&mut c[ctx.last][3]) as i8
        }
    }
    fn read_compound(&mut self, ctx: Contexts) -> [i8; 2] {
        let kind = self.comp_ref_type_ctx();
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        if !sym.flag(&mut d.comp_ref_type[kind]) {
            let c = &mut d.uni_comp_ref;
            if sym.flag(&mut c[ctx.direction][0]) {
                [5, 7]
            } else if !sym.flag(&mut c[ctx.middle][1]) {
                [1, 2]
            } else {
                [1, 3 + sym.flag(&mut c[ctx.gold][2]) as i8]
            }
        } else {
            let c = &mut d.comp_ref;
            let a = if sym.flag(&mut c[ctx.last_pair][0]) {
                3 + sym.flag(&mut c[ctx.gold][2]) as i8
            } else {
                1 + sym.flag(&mut c[ctx.last][1]) as i8
            };
            let c = &mut d.comp_bwd_ref;
            let b = if sym.flag(&mut c[ctx.back_pair][0]) {
                7
            } else {
                5 + sym.flag(&mut c[ctx.back][1]) as i8
            };
            [a, b]
        }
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
        match (&self.above, &self.before) {
            (Some(a), Some(l)) if a.refs[0] > 0 && l.refs[0] > 0 => pair_context(a, l),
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

#[test]
fn reference_counts_compare_groups_before_the_leaf_decision() {
    let c = Contexts::new([0, 1, 1, 1, 0, 0, 1, 0]);
    assert_eq!((c.direction, c.last_pair, c.last, c.gold), (2, 2, 1, 2));
    assert_eq!((c.back_pair, c.back, c.middle), (2, 0, 1));
}
