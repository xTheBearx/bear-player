//! Loop restoration unit syntax and filter parameters.

use super::*;

impl Tile<'_, '_> {
    pub(super) fn read_restoration(&mut self, r: usize, c: usize, n: usize) {
        let h = self.h;
        if h.intrabc {
            return;
        }
        for (plane, &kind) in h.lr_type.iter().enumerate().take(self.s.planes()) {
            if kind == NONE {
                continue;
            }
            self.restore_plane(r, c, n, plane);
        }
    }
    fn restore_plane(&mut self, r: usize, c: usize, n: usize, plane: usize) {
        let h = self.h;
        let (sx, sy) = if plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        };
        let shift = h.lr_shift[plane];
        let (cols, rows) = restore_units(self.s, h, plane);
        let units = |at: usize, s: usize| (at * (4 >> s)).div_ceil(1 << shift);
        let across = |at: usize| {
            if h.denom == 8 {
                units(at, sx)
            } else {
                (at * (4 >> sx) * h.denom).div_ceil(8 << shift)
            }
        };
        for y in units(r, sy)..units(r + n, sy).min(rows) {
            for x in across(c)..across(c + n).min(cols) {
                let unit = self.read_unit(plane);
                self.m.restore[plane][y * cols + x] = unit;
            }
        }
    }
    fn read_unit(&mut self, plane: usize) -> Restore {
        let (sym, d) = (&mut self.c.sym, &mut self.c.cdf);
        let kind = match self.h.lr_type[plane] {
            WIENER => WIENER * sym.flag(&mut d.use_wiener) as u8,
            SELF_GUIDED => SELF_GUIDED * sym.flag(&mut d.use_sgrproj) as u8,
            _ => sym.read(&mut d.restoration_type) as u8,
        };
        let mut unit = Restore {
            kind,
            ..Restore::default()
        };
        if kind == WIENER {
            for pass in 0..2 {
                for j in (plane > 0) as usize..3 {
                    let (low, high) = [(-5, 10), (-23, 8), (-17, 46)][j];
                    let v = &mut self.c.lr_wiener[plane][pass][j];
                    *v = near(sym, (low, high), j + 1, *v);
                    unit.wiener[pass][j] = *v;
                }
            }
        } else if kind == SELF_GUIDED {
            self.guided_weights(plane, &mut unit);
        }
        unit
    }
    fn guided_weights(&mut self, plane: usize, unit: &mut Restore) {
        let sym = &mut self.c.sym;
        let set = sym.literal(4);
        unit.set = set as u8;
        let w = &mut self.c.lr_weights[plane];
        w[0] = if SGR_PARAMS[set][0] > 0 {
            near(sym, (-96, 31), 4, w[0])
        } else {
            0
        };
        w[1] = if SGR_PARAMS[set][2] > 0 {
            near(sym, (-32, 95), 4, w[1])
        } else {
            (128 - w[0] as i32).clamp(-32, 95) as i8
        };
        unit.weights = *w;
    }
}
