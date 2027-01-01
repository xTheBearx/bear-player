//! Select predicted vectors and decode signed motion components.
use super::*;

impl Tile<'_, '_> {
    fn copy_predictor(&self, stack: &Stack) -> Mv {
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
        pred
    }
    pub(super) fn assign_mv(&mut self, stack: &Stack, index: usize) {
        if self.b.intrabc {
            let pred = self.copy_predictor(stack);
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
    fn vector_bits(sym: &mut Symbols, bits: &mut [[u16; 3]]) -> usize {
        let mut v = 0;
        for (i, bit) in bits.iter_mut().enumerate() {
            v |= (sym.flag(bit) as usize) << i;
        }
        v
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
            let v = Self::vector_bits(sym, &mut d.bit[comp][..class]);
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
}
