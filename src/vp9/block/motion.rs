//! Decode inter modes, interpolation filters and motion vector differences.
use super::*;
struct Prediction {
    at: [usize; 2],
    best: [[Mv; 2]; 2],
    ctx: usize,
}
impl Tile<'_, '_> {
    pub(super) fn inter_modes(
        &mut self,
        m: &mut Mi,
        at: [usize; 2],
        a: Near,
        l: Near,
    ) -> Option<()> {
        let h = self.h;
        m.refs = match h.seg.feature(m.segment, 2) {
            Some(r) => [r as u8, 0],
            None => self.references(a, l),
        };

        let prediction = self.best(m, at);
        let small = m.size < BLOCK_8X8;
        if h.seg.feature(m.segment, 3).is_some() {
            if small {
                return None;
            }
            m.mode = ZERO;
        } else if !small {
            m.mode = self.inter_mode(prediction.ctx);
        }

        m.filter = self.inter_filter(a, l);
        self.motion(m, &prediction);
        Some(())
    }
    fn best(&self, m: &Mi, at: [usize; 2]) -> Prediction {
        let dual = m.refs[1] > 0;
        let mut best = [[Mv::default(); 2]; 2];
        let mut ctx = 0;
        for (i, slot) in best.iter_mut().enumerate().take(1 + dual as usize) {
            let (list, c) = self.candidates(m, m.refs[i], at, None);
            if i == 0 {
                ctx = c;
            }
            *slot = list.map(|v| if self.fine(v) { v } else { coarse(v) });
        }

        Prediction { best, ctx, at }
    }
    fn inter_filter(&mut self, a: Near, l: Near) -> u8 {
        let h = self.h;
        if h.modes.filter == 4 {
            let of = |n: Near| if n.intra() { 3 } else { n.filter as usize };
            let ctx = match (of(l), of(a)) {
                (l, a) if l == a || a == 3 => l,
                (3, a) => a,
                _ => 3,
            };
            let at = ctx * 2;
            let (p, c) = (&self.probs.filter[at..], &mut self.w.counts.filter[at..]);
            tree(&mut self.r, &[0, 2, -1, -2], p, c) as u8
        } else {
            h.modes.filter as u8
        }
    }
    fn motion(&mut self, m: &mut Mi, prediction: &Prediction) {
        let small = m.size < BLOCK_8X8;
        let (w, high) = match m.size {
            0 => (1, 1),
            1 => (1, 2),
            2 => (2, 1),
            _ => (2, 2),
        };
        for y in (0..2).step_by(high) {
            for x in (0..2).step_by(w) {
                if small {
                    m.mode = self.inter_mode(prediction.ctx);
                }

                let mv = self.vectors(m, prediction, 2 * y + x);
                for b in y..y + high {
                    for (dest, v) in m.mv.iter_mut().zip(mv) {
                        dest[2 * b + x..][..w].fill(v);
                    }
                }
            }
        }
    }
    fn vectors(&mut self, m: &Mi, prediction: &Prediction, sub: usize) -> [Mv; 2] {
        let small = m.size < BLOCK_8X8;
        let dual = m.refs[1] > 0;
        let mut mv = [Mv::default(); 2];
        for (i, slot) in mv.iter_mut().enumerate().take(1 + dual as usize) {
            *slot = match m.mode {
                NEW => self.read_mv(prediction.best[i][0]),
                ZERO => Mv::default(),
                mode if small => {
                    let near = self.small_candidates(m, i, prediction.at, sub);
                    near[(mode - NEAREST) as usize]
                }
                mode => prediction.best[i][(mode - NEAREST) as usize],
            };
        }

        mv
    }
    fn inter_mode(&mut self, ctx: usize) -> u8 {
        let at = ctx * 3;
        let (p, c) = (&self.probs.mode[at..], &mut self.w.counts.mode[at..]);
        NEAREST + tree(&mut self.r, &[-2, 2, 0, 4, -1, -3], p, c) as u8
    }
    /// Whether vectors near this one have their finest precision.
    fn fine(&self, v: Mv) -> bool {
        self.h.modes.hp && v.x.unsigned_abs() < 64 && v.y.unsigned_abs() < 64
    }
    fn read_mv(&mut self, base: Mv) -> Mv {
        let fine = self.fine(base);
        let joint = tree(&mut self.r, &FOUR, &self.probs.mv, &mut self.w.counts.mv);
        let mut mv = base;
        if joint & 2 != 0 {
            mv.y = mv.y.wrapping_add(self.mv_part(0, fine));
        }
        if joint & 1 != 0 {
            mv.x = mv.x.wrapping_add(self.mv_part(1, fine));
        }
        mv
    }
    fn mv_part(&mut self, part: usize, fine: bool) -> i16 {
        #[rustfmt::skip]
        const CLASSES: [i8; 20] = [
            0, 2, -1, 4, 6, 8, -2, -3, 10, 12, -4, -5, -6, 14, 16, 18, -7, -8, -9, -10,
        ];
        let hp = self.h.modes.hp;
        let (r, p, c) = (&mut self.r, &self.probs.mv, &mut self.w.counts.mv);
        let at = 3 + part * 22;
        let negative = bit(r, p[at], &mut c[at]);
        let class = tree(r, &CLASSES, &p[at + 1..], &mut c[at + 1..]);
        let (whole, offset) = if class == 0 {
            let v = bit(r, p[at + 11], &mut c[at + 11]) as usize;
            (v, v * 3)
        } else {
            let mut v = 1 << class;
            for k in 0..class {
                v |= (bit(r, p[at + 12 + k], &mut c[at + 12 + k]) as usize) << k;
            }
            (v, 6)
        };
        let at = 47 + part * 9 + offset;
        let fraction = tree(r, &FOUR, &p[at..], &mut c[at..]);
        let at = 65 + part * 2 + (class > 0) as usize;
        let last = if fine {
            bit(r, p[at], &mut c[at])
        } else {
            // An omitted bit still counts in frames that may have it.
            c[at][1] += hp as u32;
            true
        };
        let v = (whole * 8 + fraction * 2 + last as usize + 1) as i16;
        if negative { -v } else { v }
    }
}
/// Drop the lowest bit, towards zero.
fn coarse(v: Mv) -> Mv {
    Mv {
        y: v.y / 2 * 2,
        x: v.x / 2 * 2,
    }
}
