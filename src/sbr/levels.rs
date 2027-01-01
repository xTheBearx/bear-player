//! Read SBR energy and noise envelopes with independent delta histories.
use super::*;

struct Coding {
    coarse: bool,
    bal: bool,
    noise: bool,
}

impl Coding {
    fn book(&self, delta: bool) -> (usize, i32) {
        let Self { coarse, bal, noise } = *self;
        let book = if noise && delta {
            67 + bal as usize
        } else {
            59 + 4 * coarse as usize + 2 * bal as usize + usize::from(!delta)
        };
        let bias = if coarse {
            if bal { 12 } else { 31 }
        } else if bal {
            24
        } else {
            60
        };
        (book, bias)
    }
    fn values(
        &self,
        r: &mut Bits,
        edges: &[usize],
        delta: bool,
        prev: &mut [i32; 64],
    ) -> Option<[f64; 64]> {
        let Self { coarse, bal, noise } = *self;
        let (book, bias) = self.book(delta);
        let mut v = 0;
        let step = if bal { 2 } else { 1 };
        for (j, pair) in edges.windows(2).enumerate() {
            if !delta && j == 0 {
                v = r.get(if noise {
                    5
                } else {
                    7 - coarse as usize - bal as usize
                })? as i32
                    * step
            } else {
                v = if delta { prev[pair[0]] } else { v };
                v += step * (r.code(book)? as i32 - bias)
            }
            if !(-128..=256).contains(&v) {
                return None;
            }
            prev[pair[0]..pair[1]].fill(v);
        }
        Some(prev.map(|v| v as f64 / if coarse { 1. } else { 2. }))
    }
}
impl Header {
    pub(super) fn energy(
        &self,
        r: &mut Bits,
        g: Grid,
        bal: bool,
        hist: &mut History,
    ) -> Option<Data> {
        let h = self;
        let mut energy = vec![];
        let coarse = h.amp && !(g.fine.len() == 1 && g.edges == [0, 32]);
        let coding = Coding {
            coarse,
            bal,
            noise: false,
        };
        for (i, &fine) in g.fine.iter().enumerate() {
            energy.push(coding.values(
                r,
                if fine { &h.high } else { &h.low },
                g.dt[i],
                &mut hist.energy,
            )?)
        }
        Some(Data {
            grid: g,
            energy,
            noise: vec![],
            tone: [false; 64],
        })
    }
}
impl Data {
    pub(super) fn noise(
        &mut self,
        r: &mut Bits,
        h: &Header,
        bal: bool,
        hist: &mut History,
    ) -> Option<()> {
        let coding = Coding {
            coarse: true,
            bal,
            noise: true,
        };
        for &dt in &self.grid.dn {
            self.noise
                .push(coding.values(r, &h.noise, dt, &mut hist.noise)?)
        }
        Some(())
    }
}
impl Header {
    fn coupled(&self, data: &mut [Data], noise: bool) -> Option<()> {
        let [left, right] = data else { return None };
        let range = self.high[0]..*self.high.last()?;
        for (a, b) in left.levels(noise).iter_mut().zip(right.levels(noise)) {
            for k in range.clone() {
                let sum = 2f64.powf(if noise { 7. - a[k] } else { 7. + a[k] });
                a[k] = sum / (1. + 2f64.powf(12. - b[k]));
                b[k] = sum - a[k];
            }
        }
        Some(())
    }
    pub(super) fn balance(&self, data: &mut [Data], coupled: bool) -> Option<()> {
        for noise in [false, true] {
            if coupled {
                self.coupled(data, noise)?;
            } else {
                for d in &mut *data {
                    d.independent(noise);
                }
            }
        }
        Some(())
    }
}
impl Data {
    fn independent(&mut self, noise: bool) {
        for v in self.levels(noise).iter_mut().flatten() {
            *v = 2f64.powf(if noise { 6. - *v } else { 6. + *v });
        }
    }
    fn levels(&mut self, noise: bool) -> &mut [[f64; 64]] {
        if noise {
            &mut self.noise
        } else {
            &mut self.energy
        }
    }
}
