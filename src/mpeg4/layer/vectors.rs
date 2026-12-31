//! Bidirectional and global motion vector derivation.
use super::*;

fn split(p: i32, d: i32, [pp, pb]: [i64; 2]) -> [i32; 2] {
    let (pp, pb) = (pp.max(1), pb);
    let p = p as i64;
    let a = (p * pb / pp) as i32 + d;
    let b = if d != 0 {
        a - p as i32
    } else {
        (p * (pb - pp) / pp) as i32
    };
    [a, b]
}
fn round(v: i64, n: u32) -> i64 {
    if n == 0 {
        v
    } else {
        // Halves go away from zero.
        (v + (1 << (n - 1)) - i64::from(v <= 0)) >> n
    }
}
struct Direct(Vector);
impl Direct {
    fn set(&self, mb: &mut Macroblock, n: usize, v: [i16; 2], times: [i64; 2]) {
        let d = self.0;
        for k in 0..2 {
            let [a, b] = split(v[k] as i32, d[k], times);
            mb.vectors[0][n][k] = a;
            mb.vectors[1][n][k] = b
        }
    }
    fn fields(&self, d: &mut Decoder, next: &Frame, i: usize) {
        d.mb.shape = Shape::Fields;
        let (v, select) = next.fields[i];
        d.mb.select = [select, [false, true]];
        for f in 0..2 {
            let change = select[f] as i64 - f as i64;
            let change = if d.head.top_first { -change } else { change };
            let times = d.head.field_times.map(|t| (t + change) & 0xffff);
            self.set(&mut d.mb, f, v[f], times)
        }
    }
}
impl Decoder {
    pub(super) fn bidirectional_vectors(&mut self, b: &mut Bits, fields: bool) -> Option<()> {
        for (list, used) in [self.mb.forward, self.mb.backward].into_iter().enumerate() {
            if !used {
                continue;
            }
            let range = self.head.codes[list];
            for f in 0..1 + fields as usize {
                let near = self.predicted[list][f];
                let x = self.component(b, near[0], range)?;
                let y = near[1];
                let y = self.component(b, if fields { y / 2 } else { y }, range)?;
                self.mb.vectors[list][f] = [x, y];
                if fields {
                    self.predicted[list][f] = [x, 2 * y]
                } else {
                    self.predicted[list] = [[x, y]; 2]
                }
            }
        }

        Some(())
    }
    /// Scale the vectors of the next picture to the time of this one.
    pub(super) fn direct(&mut self, next: &Frame, d: Vector) {
        self.mb.forward = true;
        self.mb.backward = true;
        let i = self.index();

        let direct = Direct(d);
        let kind = next.kinds[i];
        if kind & FOUR != 0 {
            self.mb.shape = Shape::Four;
            for n in 0..4 {
                let v = next.vectors[self.corner(n)];
                direct.set(&mut self.mb, n, v, self.head.times)
            }
        } else if kind & FIELDS != 0 {
            direct.fields(self, next, i)
        } else {
            let v = next.vectors[self.corner(0)];
            direct.set(&mut self.mb, 0, v, self.head.times);
            if self.quarter && !self.stream.bugs.direct_blocks {
                self.mb.shape = Shape::Four;
                for v in &mut self.mb.vectors {
                    *v = [v[0]; 4]
                }
            }
        }
    }
    /// The mean vector of global motion within the macroblock.
    pub(super) fn mean(&self) -> Vector {
        let w = &self.head.warp;
        let fine = self.quarter as u32;
        let a = w.accuracy;
        let most = 1i32 << (self.head.codes[0] + 4);
        let one = |k: usize| {
            let o = w.offset[0][k];
            let sum = if w.points == 1 {
                if self.stream.early_divx() && a >= fine {
                    (o / (1 << (a - fine))) as i64
                } else {
                    round((o as i64) << fine, a)
                }
            } else {
                self.mean_component(k, o)
            };
            sum.clamp(-most as i64, most as i64 - 1) as i32
        };
        [one(0), one(1)]
    }

    fn mean_component(&self, k: usize, o: i32) -> i64 {
        let w = &self.head.warp;
        let a = w.accuracy;
        let fine = self.quarter as u32;
        let [x, y] = self.at.map(|v| v as i32);
        let mut d = w.delta[k];
        d[k] = d[k].wrapping_sub(1 << (16 + a + 1));
        let start = o
            .wrapping_add(d[0].wrapping_mul(16 * x))
            .wrapping_add(d[1].wrapping_mul(16 * y));
        let mut sum = 0i32;
        for r in 0..16 {
            let mut v = start.wrapping_add(d[1].wrapping_mul(r));
            for _ in 0..16 {
                sum = sum.wrapping_add(v >> 16);
                v = v.wrapping_add(d[0])
            }
        }
        round(sum as i64, a + 8 - fine)
    }
}

#[test]
fn direct_offsets_round_negative_motion_and_preserve_delta() {
    assert_eq!(split(-5, 0, [3, 1]), [-1, 3]);
    assert_eq!(split(-5, 2, [3, 1]), [1, 6]);
    assert_eq!(split(3, 0, [0, 1]), [3, 0]);
}
