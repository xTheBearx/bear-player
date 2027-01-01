//! Decode coarse energies and allocate the CELT band budget.

use super::*;

impl Band {
    fn new(i: usize, lm: usize, ch: usize) -> Self {
        let n = ((B[i + 1] - B[i]) << lm) as i32;
        let cap = (CACHE_CAPS50[(2 * lm + ch - 1) * 21 + i] + 64) * n * ch as i32 / 4;
        Self {
            n,
            cap,
            boost: 0,
            threshold: (8 * ch as i32).max(3 * n / 2),
            trim: 0,
            bits: 0,
            fine: 0,
            priority: false,
            tf: 0,
        }
    }
}
impl Layout {
    pub(super) fn new(start: usize, end: usize, lm: usize, ch: usize) -> Self {
        let bands = (0..end).map(|i| Band::new(i, lm, ch)).collect();
        Self {
            start,
            end,
            lm,
            ch,
            bands,
            transient: false,
            spread: 2,
            dual: false,
            intensity: 0,
            coded: end,
            balance: 0,
            anti: 0,
        }
    }
    pub(super) fn energies(&mut self, r: &mut Range, e: &mut [[f64; 21]; 2]) {
        let budget = r.data.len() as i32 * 8;
        self.transient = self.lm > 0 && r.tell() + 3 <= budget && r.flag(3);
        let intra = r.tell() + 3 <= budget && r.flag(3);
        let alpha = if intra {
            0.
        } else {
            [29440., 26112., 21248., 16384.][self.lm] / 32768.
        };
        let beta = if intra {
            4915.
        } else {
            [30147., 22282., 12124., 6554.][self.lm]
        } / 32768.;
        let mut prev = [0.; 2];
        for (i, _) in self.bands.iter().enumerate().skip(self.start) {
            for (values, history) in e.iter_mut().zip(&mut prev).take(self.ch) {
                let q = self.coarse(r, budget, intra, i);
                values[i] = values[i].max(-9.) * alpha + *history + q;
                *history += q * (1. - beta);
            }
        }
        self.time_frequency(r, budget);
    }
    fn coarse(&self, r: &mut Range, budget: i32, intra: bool, i: usize) -> f64 {
        let left = budget - r.tell();
        (if left >= 15 {
            r.laplace((self.lm * 2 + intra as usize) * 42 + i.min(20) * 2)
        } else if left >= 2 {
            [0, -1, 1][r.pdf(&[2, 1, 1])]
        } else if left >= 1 {
            -(r.flag(1) as i32)
        } else {
            -1
        }) as f64
    }
    fn time_frequency(&mut self, r: &mut Range, budget: i32) {
        let mut cost = if self.transient { 2 } else { 4 };
        let reserve = self.lm > 0 && r.tell() + cost < budget;
        let mut flip = false;
        let mut any = false;
        for b in &mut self.bands[self.start..] {
            if r.tell() + cost <= budget - reserve as i32 {
                flip ^= r.flag(cost as usize)
            }
            any |= flip;
            b.tf = flip as i32;
            cost = if self.transient { 4 } else { 5 };
        }
        let opts = [
            [0, -1, 0, -1, 0, -1, 0, -1],
            [0, -1, 0, -2, 1, 0, 1, -1],
            [0, -2, 0, -3, 2, 0, 1, -1],
            [0, -2, 0, -3, 3, 0, 1, -1],
        ][self.lm];
        let base = 4 * self.transient as usize;
        let sel =
            reserve && opts[base + any as usize] != opts[base + 2 + any as usize] && r.flag(1);
        for b in &mut self.bands[self.start..] {
            b.tf = opts[base + 2 * sel as usize + b.tf as usize];
        }
        if r.tell() + 4 <= budget {
            self.spread = r.pdf(&[7, 2, 21, 2]);
        }
    }
    pub(super) fn allocate(&mut self, r: &mut Range) {
        let stop = self.boost(r);
        let mut budget = self.reserve(r);
        budget.sum = self.interpolate(budget.total);
        self.trim_bands(r, stop, &mut budget);
        self.distribute(r, budget);
        self.fine_bits();
    }
}
impl Layout {
    fn boost(&mut self, r: &mut Range) -> usize {
        let c = self.ch as i32;
        let mut budget = r.data.len() as i32 * 64;
        let mut cost = 6;
        let mut stop = self.start;
        for (i, b) in self.bands.iter_mut().enumerate().skip(self.start) {
            let mut p = cost;
            let width = b.n * c;
            while r.frac() + 8 * p < budget && b.boost < b.cap {
                if !r.flag(p as usize) {
                    break;
                }
                let q = (8 * width).min(width.max(48));
                b.boost += q;
                budget -= q;
                p = 1;
            }
            if b.boost > 0 {
                cost = (cost - 1).max(2);
                stop = i;
            }
        }
        self.apply_trim(r, budget);
        stop
    }
    fn apply_trim(&mut self, r: &mut Range, budget: i32) {
        let (c, lm) = (self.ch as i32, self.lm as i32);
        let trim = if r.frac() + 48 <= budget {
            r.pdf(&[2, 2, 5, 10, 22, 46, 22, 10, 5, 2, 2]) as i32
        } else {
            5
        };
        for (i, b) in self.bands.iter_mut().enumerate().skip(self.start) {
            b.trim = (b.n * c * (trim - 5 - lm) * (self.end - i - 1) as i32) >> 3;
            if b.n == 1 {
                b.trim -= 8 * c
            }
        }
    }
    fn reserve(&mut self, r: &Range) -> Budget {
        let c = self.ch as i32;
        let lm = self.lm as i32;
        let mut total = r.data.len() as i32 * 64 - r.frac() - 1;
        if self.transient && lm >= 2 && total >= (lm + 2) * 8 {
            self.anti = 8
        }
        total = (total - self.anti).max(0);
        let skip = if total >= 8 { 8 } else { 0 };
        total -= skip;
        let intensity = if c == 2 && total >= log_cost(self.end - self.start) {
            log_cost(self.end - self.start)
        } else {
            0
        };
        total -= intensity;
        let dual = if intensity > 0 && total >= 8 { 8 } else { 0 };
        total -= dual;

        Budget {
            total,
            skip,
            intensity,
            dual,
            sum: 0,
        }
    }
    fn interpolate(&mut self, total: i32) -> i32 {
        let mut lo = 0;
        for j in 1..=10 {
            if self.spend(j, 0) > total {
                break;
            }
            lo = j;
        }
        let mut frac = 0;
        for step in [32, 16, 8, 4, 2, 1] {
            if self.spend(lo, frac + step) <= total {
                frac += step
            }
        }
        self.spend(lo, frac)
    }

    fn spend(&mut self, lo: usize, frac: i32) -> i32 {
        let c = self.ch as i32;
        let mut sum = 0;
        let mut active = false;
        for i in (self.start..self.end).rev() {
            let b = &mut self.bands[i];
            let a = b.allocation(i, c, lo);

            let v = a + (((b.allocation(i, c, lo + 1) - a).max(0) * frac) >> 6);
            active |= v >= b.threshold;
            b.bits = if active {
                v.min(b.cap)
            } else if v >= 8 * c {
                8 * c
            } else {
                0
            };
            sum += b.bits;
        }

        sum
    }
    fn trim_bands(&mut self, r: &mut Range, stop: usize, budget: &mut Budget) {
        let c = self.ch as i32;
        let mut end = self.end;
        loop {
            let i = end - 1;
            if i <= stop {
                budget.total += budget.skip;
                break;
            }
            let left = budget.total - budget.sum;
            let width = (B[end] - B[self.start]) as i32;
            let bonus = (left / width) * (B[end] - B[i]) as i32
                + (left % width - (B[i] - B[self.start]) as i32).max(0);
            let b = &mut self.bands[i];
            let value = b.bits + bonus;
            if value >= b.threshold.max(c * 8 + 8) {
                if r.flag(1) {
                    break;
                }
                budget.sum += 8;
            }
            budget.remove(i - self.start, b, c, value);
            end -= 1;
        }
        self.coded = end;
    }
    fn distribute(&mut self, r: &mut Range, budget: Budget) {
        let Budget {
            mut total,
            dual,
            intensity,
            sum,
            ..
        } = budget;
        let end = self.coded;
        if intensity > 0 {
            self.intensity = self.start + r.uint((end - self.start + 1) as u32) as usize
        }
        if self.intensity <= self.start {
            total += dual
        } else if dual > 0 {
            self.dual = r.flag(1)
        }
        let width = (B[end] - B[self.start]) as i32;
        let each = (total - sum) / width;
        let mut extra = total - sum - each * width;
        for i in self.start..end {
            let n = (B[i + 1] - B[i]) as i32;
            let x = n.min(extra);
            extra -= x;
            self.bands[i].bits += each * n + x;
        }
    }
    fn fine_bits(&mut self) {
        let end = self.coded;
        let c = self.ch as i32;
        let lm = self.lm as i32;
        // Excess bits are passed to the next band after reserving fine energy.
        let mut carry = 0;
        for i in self.start..self.end {
            let b = &mut self.bands[i];
            if i >= end {
                b.fine = b.bits / (8 * c);
                b.bits = 0;
                b.priority = b.fine < 1;
                continue;
            }

            let coupled = c == 2 && b.n > 2 && !self.dual && i < self.intensity;
            carry = b.reserve_fine(c, LOG[i] + lm * 8, coupled, carry);
        }
        self.balance = carry;
    }
}

struct Budget {
    total: i32,
    skip: i32,
    intensity: i32,
    dual: i32,
    sum: i32,
}
impl Budget {
    fn remove(&mut self, distance: usize, b: &mut Band, c: i32, value: i32) {
        self.sum -= b.bits;
        if self.intensity > 0 {
            self.sum -= self.intensity;
            self.intensity = log_cost(distance);
            self.sum += self.intensity;
        }
        b.bits = if value >= c * 8 { 8 * c } else { 0 };
        self.sum += b.bits;
    }
}
fn log_cost(n: usize) -> i32 {
    ((n as f64 + 1.).log2() * 8.).ceil() as i32
}

impl Band {
    fn allocation(&self, i: usize, c: i32, j: usize) -> i32 {
        if j == 11 {
            return (self.cap + self.trim).max(0) + self.boost;
        }
        let base = (self.n * c * BAND_ALLOCATION[j * 21 + i]) >> 2;
        (if base > 0 {
            (base + self.trim).max(0)
        } else {
            0
        }) + if j > 0 { self.boost } else { 0 }
    }
    fn reserve_fine(&mut self, c: i32, width_log: i32, coupled: bool, carry: i32) -> i32 {
        self.bits += carry;
        let mut excess;
        if self.n > 1 {
            excess = (self.bits - self.cap).max(0);
            self.bits -= excess;

            let den = c * self.n + i32::from(coupled);
            self.fine_energy(c, den, den * width_log);
        } else {
            excess = (self.bits - 8 * c).max(0);
            self.bits -= excess;
            self.priority = true
        }
        if excess > 0 {
            let more = (excess / (8 * c)).min(8 - self.fine);
            self.fine += more;
            self.priority = more * 8 * c >= excess - carry;
            excess -= more * 8 * c;
        }

        excess
    }
    fn fine_energy(&mut self, c: i32, den: i32, log: i32) {
        let mut offset = (log >> 1) - den * 21;
        if self.n == 2 {
            offset += den * 2;
        }
        if self.bits + offset < den * 16 {
            offset += log >> 2
        } else if self.bits + offset < den * 24 {
            offset += log >> 3
        }
        self.fine = ((self.bits + offset + den * 4).max(0) / (den * 8))
            .min(self.bits / (8 * c))
            .min(8);
        self.priority = self.fine * den * 8 >= self.bits + offset;
        self.bits -= self.fine * 8 * c;
    }
}
