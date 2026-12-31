//! Invert DTS-HD prediction and combine the reconstructed frequency bands.
use super::*;

/// Lifting steps of the filters between two bands. `low` starts with eight
/// older samples, and each step moves it back by one.
pub(super) fn merge(low: &mut [i32], high: &mut [i32]) {
    fn step(to: &mut [i32], from: &[i32], c: i32, bits: u32) {
        for (to, &v) in to.iter_mut().zip(from) {
            *to = to.wrapping_sub(mul(v, c, bits))
        }
    }
    let n = high.len();
    let now = &mut low[PAST..];
    step(now, high, BANDS[0], 22);
    step(high, now, BANDS[1], 22);
    step(now, high, BANDS[2], 22);
    step(high, now, BANDS[3], 22);
    for i in 0..8 {
        let now = &mut low[PAST - i..][..n];
        step(now, high, BANDS[i + 4], 23);
        step(high, now, BANDS[i + 12], 23);
        step(now, high, BANDS[i + 4], 23)
    }
}
pub(super) fn residuals(b: &mut Bits, rice: bool, bits: usize, out: &mut [i32]) -> Option<()> {
    if rice {
        for v in out {
            *v = b.rice(bits)?
        }
    } else if bits == 0 {
        out.fill(0)
    } else {
        for v in out {
            *v = b.folded(bits)?
        }
    }
    Some(())
}
/// Bits below those of the main part.
pub(super) fn low_width(bits: usize, dropped: usize, fixed: usize) -> usize {
    match fixed {
        0 if bits > 0 && dropped > 0 => bits + dropped - 1,
        0 => bits + dropped,
        n => n,
    }
}
impl Band {
    pub(super) fn predict(&mut self) {
        for (i, list) in self.samples.iter_mut().enumerate() {
            let c = &self.adaptive[i];
            if c.is_empty() {
                for _ in 0..self.fixed[i] {
                    let mut sum = 0i32;
                    for v in list.iter_mut() {
                        sum = sum.wrapping_add(*v);
                        *v = sum
                    }
                }
                continue;
            }
            for n in c.len()..list.len() {
                let (past, v) = list.split_at_mut(n);
                let sum = c
                    .iter()
                    .zip(past.iter().rev())
                    .fold(0i64, |s, (&c, &v)| s.wrapping_add(c as i64 * v as i64));
                v[0] = v[0].wrapping_sub(clip(round(sum, 16)))
            }
        }
        let Some((order, factors)) = &self.pairs else {
            return;
        };
        for (pair, &c) in self.samples.as_chunks_mut::<2>().0.iter_mut().zip(factors) {
            if c != 0 {
                let [a, b] = pair;
                for (b, &a) in b.iter_mut().zip(&*a) {
                    *b = b.wrapping_add(a.wrapping_mul(c).wrapping_add(4) >> 3)
                }
            }
        }
        // Duplicates in a damaged order leave a channel silent.
        let mut old = std::mem::take(&mut self.samples);
        let n = old.first().map_or(0, Vec::len);
        self.samples = vec![vec![]; old.len()];
        for (list, &to) in old.iter_mut().zip(order) {
            self.samples[to] = std::mem::take(list)
        }
        for list in self.samples.iter_mut().filter(|l| l.is_empty()) {
            *list = vec![0; n]
        }
    }
    /// Put the low bits below the others.
    pub(super) fn assemble(&mut self, fixed: usize) {
        for (i, list) in self.samples.iter_mut().enumerate() {
            let (bits, dropped) = (self.low_bits[i], self.dropped[i]);
            let shift = low_width(bits, dropped, fixed) as u32;
            if shift == 0 {
                continue;
            }
            for v in list.iter_mut() {
                *v = v.wrapping_shl(shift)
            }
            if bits > 0 {
                for (v, &low) in list.iter_mut().zip(&self.low[i]) {
                    *v = v.wrapping_add(low.wrapping_shl(dropped as u32))
                }
            }
        }
    }
}
