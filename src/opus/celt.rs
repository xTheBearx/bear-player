// RFC 6716 sections 4.1, 4.3. Allocations are measured in eighths of a bit.
use super::{Range, model::*};
const B: [usize; 22] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 20, 24, 28, 34, 40, 48, 60, 78, 100,
];
const LOG: [i32; 21] = [
    0, 0, 0, 0, 0, 0, 0, 0, 8, 8, 8, 8, 16, 16, 16, 21, 21, 24, 29, 34, 36,
];
impl Range<'_> {
    fn raw(&mut self, n: usize) -> u32 {
        let mut v = 0;
        for i in 0..n {
            let pos = self.raw_bits;
            self.raw_bits += 1;
            if pos / 8 < self.data.len() {
                v |= (((self.data[self.data.len() - 1 - pos / 8] >> (pos % 8)) & 1) as u32) << i
            }
        }
        v
    }
    pub(super) fn tell(&self) -> i32 {
        (self.pos * 8 + self.raw_bits + 9) as i32 - (32 - self.range.leading_zeros()) as i32
    }
    fn frac(&self) -> i32 {
        let mut x = self.range >> (16 - self.range.leading_zeros());
        let mut n = 0;
        for _ in 0..3 {
            x = x * x >> 15;
            let up = x >> 16;
            n = 2 * n + up;
            x >>= up
        }
        8 * self.tell() - n as i32
    }
    fn pdf(&mut self, masses: &[u32]) -> usize {
        let n = masses.iter().sum();
        let v = self.point(n);
        let mut lo = 0;
        for (i, &m) in masses.iter().enumerate() {
            if v < lo + m {
                self.take(lo, lo + m, n);
                return i;
            }
            lo += m
        }
        unreachable!()
    }
    fn point(&self, total: u32) -> u32 {
        (total - 1).saturating_sub(self.value / (self.range / total))
    }
    fn take(&mut self, lo: u32, hi: u32, total: u32) {
        let unit = self.range / total;
        let base = unit * (total - hi);
        self.value -= base;
        self.range = if lo == 0 {
            self.range - base
        } else {
            (hi - lo) * unit
        };
        self.normalize();
    }
    pub(super) fn flag(&mut self, bits: usize) -> bool {
        let n = 1 << bits;
        let yes = self.value < self.range >> bits;
        if yes {
            self.take(n - 1, n, n)
        } else {
            self.take(0, n - 1, n)
        }
        yes
    }
    pub(super) fn uint(&mut self, n: u32) -> u32 {
        if n <= 1 {
            return 0;
        }
        let bits = (32 - (n - 1).leading_zeros()).saturating_sub(8);
        let total = ((n - 1) >> bits) + 1;
        let a = self.point(total);
        self.take(a, a + 1, total);
        ((a << bits) | self.raw(bits as usize)).min(n - 1)
    }
    fn laplace(&mut self, at: usize) -> i32 {
        let zero = E_PROB_MODEL[at] as u32 * 128;
        let decay = E_PROB_MODEL[at + 1] as u32 * 64;
        let x = self.point(32768);
        if x < zero {
            self.take(0, zero, 32768);
            return 0;
        }
        let mut lo = zero;
        let mut size = ((32768 - 32 - zero) * (16384 - decay) >> 15) + 1;
        let mut v = 1;
        while size > 1 && x >= lo + 2 * size {
            lo += 2 * size;
            size = ((size - 1) * decay >> 14) + 1;
            v += 1;
        }
        if size == 1 {
            let more = (x - lo) / 2;
            lo += 2 * more;
            v += more as i32;
        }
        if x >= lo + size {
            lo += size
        } else {
            v = -v
        }
        self.take(lo, (lo + size).min(32768), 32768);
        v
    }
}
#[derive(Default, Clone)]
pub(super) struct Celt {
    energy: [[f64; 21]; 2],
    history: [Vec<f64>; 2],
    overlap: [Vec<f64>; 2],
    mem: [f64; 2],
    pitch: [Pitch; 2],
    seed: u32,
}
#[derive(Default, Copy, Clone)]
struct Pitch {
    period: usize,
    gain: f64,
    tap: usize,
}
struct Band {
    n: i32,
    boost: i32,
    cap: i32,
    threshold: i32,
    trim: i32,
    bits: i32,
    fine: i32,
    priority: bool,
    tf: i32,
}
struct Layout {
    start: usize,
    end: usize,
    lm: usize,
    ch: usize,
    transient: bool,
    spread: usize,
    dual: bool,
    intensity: usize,
    coded: usize,
    balance: i32,
    anti: i32,
    bands: Vec<Band>,
}
impl Layout {
    fn new(start: usize, end: usize, lm: usize, ch: usize) -> Self {
        let mut bands = Vec::new();
        for i in 0..end {
            let n = ((B[i + 1] - B[i]) << lm) as i32;
            let cap = (CACHE_CAPS50[(2 * lm + ch - 1) * 21 + i] + 64) * n * ch as i32 / 4;
            bands.push(Band {
                n,
                cap,
                boost: 0,
                threshold: (8 * ch as i32).max(3 * n / 2),
                trim: 0,
                bits: 0,
                fine: 0,
                priority: false,
                tf: 0,
            });
        }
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
    fn energies(&mut self, r: &mut Range, e: &mut [[f64; 21]; 2]) {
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
        for i in self.start..self.end {
            for c in 0..self.ch {
                let left = budget - r.tell();
                let q = if left >= 15 {
                    r.laplace((self.lm * 2 + intra as usize) * 42 + i.min(20) * 2)
                } else if left >= 2 {
                    [0, -1, 1][r.pdf(&[2, 1, 1])]
                } else if left >= 1 {
                    -(r.flag(1) as i32)
                } else {
                    -1
                } as f64;
                e[c][i] = e[c][i].max(-9.) * alpha + prev[c] + q;
                prev[c] += q * (1. - beta);
            }
        }
        let mut cost = if self.transient { 2 } else { 4 };
        let reserve = self.lm > 0 && r.tell() + cost + 1 <= budget;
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
    fn allocate(&mut self, r: &mut Range) {
        let c = self.ch as i32;
        let lm = self.lm as i32;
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
        let mut total = r.data.len() as i32 * 64 - r.frac() - 1;
        if self.transient && lm >= 2 && total >= (lm + 2) * 8 {
            self.anti = 8
        }
        total = (total - self.anti).max(0);
        let skip = if total >= 8 { 8 } else { 0 };
        total -= skip;
        let log = |n: usize| ((n as f64 + 1.).log2() * 8.).ceil() as i32;
        let mut intensity = if c == 2 && total >= log(self.end - self.start) {
            log(self.end - self.start)
        } else {
            0
        };
        total -= intensity;
        let dual = if c == 2 && total >= 8 { 8 } else { 0 };
        total -= dual;
        let allocation = |i: usize, b: &Band, j: usize| {
            if j == 11 {
                return (b.cap + b.trim).max(0) + b.boost;
            }
            let base = b.n * c * BAND_ALLOCATION[j * 21 + i] >> 2;
            (if base > 0 { (base + b.trim).max(0) } else { 0 }) + if j > 0 { b.boost } else { 0 }
        };
        let mut sum = 0;
        let mut lo = 0;
        for j in 1..=10 {
            sum = 0;
            let mut active = false;
            for i in (self.start..self.end).rev() {
                let b = &self.bands[i];
                let v = allocation(i, b, j);
                active |= v >= b.threshold;
                sum += if active {
                    v.min(b.cap)
                } else if v >= 8 * c {
                    8 * c
                } else {
                    0
                };
            }
            if sum > total {
                break;
            }
            lo = j;
        }
        let mut frac = 0;
        for step in [32, 16, 8, 4, 2, 1, 0] {
            sum = 0;
            let mut active = false;
            for i in (self.start..self.end).rev() {
                let b = &mut self.bands[i];
                let a = allocation(i, b, lo);
                let v = a + (((allocation(i, b, lo + 1) - a).max(0) * (frac + step)) >> 6);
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
            if sum <= total {
                frac += step
            }
        }
        let mut end = self.end;
        loop {
            let i = end - 1;
            if i <= stop {
                total += skip;
                break;
            }
            let left = total - sum;
            let width = (B[end] - B[self.start]) as i32;
            let bonus = (left / width) * (B[end] - B[i]) as i32
                + (left % width - (B[i] - B[self.start]) as i32).max(0);
            let b = &mut self.bands[i];
            let value = b.bits + bonus;
            if value >= b.threshold.max(c * 8 + 8) {
                if r.flag(1) {
                    break;
                }
                sum += 8;
            }
            sum -= b.bits;
            if intensity > 0 {
                sum -= intensity;
                intensity = log(i - self.start);
                sum += intensity;
            }
            b.bits = if value >= c * 8 { 8 * c } else { 0 };
            sum += b.bits;
            end -= 1;
        }
        self.coded = end;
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
            b.bits += carry;
            let mut excess;
            if b.n > 1 {
                excess = (b.bits - b.cap).max(0);
                b.bits -= excess;
                let den = c * b.n
                    + if c == 2 && b.n > 2 && !self.dual && i < self.intensity {
                        1
                    } else {
                        0
                    };
                let log = den * (LOG[i] + lm * 8);
                let mut offset = (log >> 1) - den * 21;
                if b.n == 2 {
                    offset += den * 2;
                }
                if b.bits + offset < den * 16 {
                    offset += log >> 2
                } else if b.bits + offset < den * 24 {
                    offset += log >> 3
                }
                b.fine = ((b.bits + offset + den * 4).max(0) / (den * 8))
                    .min(b.bits / (8 * c))
                    .min(8);
                b.priority = b.fine * den * 8 >= b.bits + offset;
                b.bits -= b.fine * 8 * c;
            } else {
                excess = (b.bits - 8 * c).max(0);
                b.bits -= excess;
                b.priority = true
            }
            if excess > 0 {
                let more = (excess / (8 * c)).min(8 - b.fine);
                b.fine += more;
                b.priority = more * 8 * c >= excess - carry;
                excess -= more * 8 * c;
            }
            carry = excess;
        }
        self.balance = carry;
    }
}
// Counts for signed pulse vectors. Saturate beyond the range of one symbol.
fn codebook(n: usize, k: usize) -> u64 {
    use std::sync::OnceLock;
    static TABLE: OnceLock<Vec<Vec<u64>>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut v = vec![vec![0u64; 129]; 177];
        v[0][0] = 1;
        for i in 1..=176 {
            v[i][0] = 1;
            for j in 1..=128 {
                v[i][j] = (v[i - 1][j] + v[i][j - 1] + v[i - 1][j - 1]).min(1 << 32)
            }
        }
        v
    })[n][k]
}
fn pulses(i: usize) -> usize {
    if i < 8 {
        i
    } else {
        (8 + (i & 7)) << ((i >> 3) - 1)
    }
}
// The standardized pulse cache rounds the 11-dimensional, 9-pulse
// entry one eighth-bit higher than the mathematical ceiling.
fn cost(n: usize, i: usize) -> i32 {
    let size = codebook(n, pulses(i));
    if n == 11 && i == 9 {
        return 1 + ((size as f64).log2() * 8.).ceil() as i32;
    }
    if size >= 1 << 32 {
        return 10000;
    }
    ((size as f64).log2() * 8.).ceil() as i32
}
fn norm(x: &mut [f64], gain: f64) {
    let a = gain / x.iter().map(|v| v * v).sum::<f64>().max(1e-20).sqrt();
    for v in x {
        *v *= a
    }
}
fn rotate(x: &mut [f64], step: usize, angle: f64) {
    let len = x.len();
    if len <= step {
        return;
    }
    let (s, c) = (-angle).sin_cos();
    let mut turn = |i: usize| {
        let (a, b) = (x[i], x[i + step]);
        x[i] = a * c + b * s;
        x[i + step] = b * c - a * s;
    };
    for i in 0..len - step {
        turn(i)
    }
    for i in (0..=len.saturating_sub(2 * step + 1)).rev() {
        turn(i)
    }
}
struct Shape<'a, 'b> {
    r: &'a mut Range<'b>,
    spread: usize,
    remaining: i32,
    seed: &'a mut u32,
}
impl Shape<'_, '_> {
    fn vector(&mut self, x: &mut [f64], bits: i32, blocks: usize, low: &[f64]) {
        let n = x.len();
        let mut index = 0;
        for i in 1..=40 {
            let v = cost(n, i);
            if v == 10000 || v > self.remaining || v - bits >= bits - cost(n, index) {
                break;
            }
            index = i;
        }
        self.remaining -= cost(n, index);
        let k = pulses(index);
        if k == 0 {
            for (j, a) in x.iter_mut().enumerate() {
                *self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *a = if low.len() == n {
                    low[j]
                        + if *self.seed & 32768 != 0 {
                            1. / 256.
                        } else {
                            -1. / 256.
                        }
                } else {
                    (*self.seed as i32) as f64
                };
            }
            norm(x, 1.);
            return;
        }
        let mut code = self.r.uint(codebook(n, k) as u32) as u64;
        let mut left = k;
        for (i, a) in x.iter_mut().enumerate() {
            let d = n - i;
            let mut p = (codebook(d - 1, left) + codebook(d, left)) / 2;
            let sign = if code >= p {
                code -= p;
                -1.
            } else {
                1.
            };
            let old = left;
            p -= codebook(d - 1, left);
            while p > code {
                left -= 1;
                p -= codebook(d - 1, left)
            }
            *a = sign * (old - left) as f64;
            code -= p;
        }
        norm(x, 1.);
        if self.spread != 0 && 2 * k < n {
            let ratio = n as f64 / (n + [0, 15, 10, 5][self.spread] * k) as f64;
            let angle = std::f64::consts::FRAC_PI_4 * ratio * ratio;
            for part in x.chunks_exact_mut(n / blocks) {
                if part.len() >= 8 {
                    rotate(
                        part,
                        (part.len() as f64).sqrt().round() as usize,
                        std::f64::consts::FRAC_PI_2 - angle,
                    )
                }
                rotate(part, 1, angle)
            }
        }
    }
    // Decode relative gains and divide the available shape budget.
    fn angle(
        &mut self,
        n: usize,
        bits: i32,
        log: i32,
        stereo: bool,
        multi: bool,
        intensity: bool,
    ) -> (i32, i32, i32, bool) {
        let den = 2 * n as i32 - 1 - i32::from(stereo && n == 2);
        let offset = log / 2 - if stereo && n == 2 { 16 } else { 4 };
        let qb = ((bits + den * offset) / den).min(bits - log - 32).min(64);
        let q = if qb < 4 || intensity {
            1
        } else {
            (((2f64.powf(qb as f64 / 8.) / 2.).round() as u32) * 2).min(256)
        };
        let before = self.r.frac();
        let mut inv = false;
        let theta = if q == 1 {
            if stereo && bits > 16 && self.remaining > 16 {
                inv = self.r.flag(2)
            }
            0
        } else {
            let index = if stereo && n > 2 {
                let mid = q / 2;
                let total = 3 * (mid + 1) + mid;
                let x = self.r.point(total);
                let i = if x < 3 * (mid + 1) {
                    x / 3
                } else {
                    x - 2 * (mid + 1)
                };
                let lo = if i <= mid { 3 * i } else { i + 2 * (mid + 1) };
                self.r.take(lo, lo + if i <= mid { 3 } else { 1 }, total);
                i
            } else if multi || stereo {
                self.r.uint(q + 1)
            } else {
                let total = (q / 2 + 1).pow(2);
                let x = self.r.point(total);
                let mut lo = 0;
                let mut i = 0u32;
                loop {
                    let hi = lo + 1 + i.min(q - i);
                    if hi > x {
                        self.r.take(lo, hi, total);
                        break i;
                    }
                    lo = hi;
                    i += 1;
                }
            };
            (index * 16384 / q) as i32
        };
        let used = self.r.frac() - before;
        self.remaining -= used;
        let delta = match theta {
            0 => -16384,
            16384 => 16384,
            _ => {
                let mul = |a: i32, b: i32| (a * b + 16384) >> 15;
                let cos = |v: i32| {
                    let a = (4096 + v * v) >> 13;
                    32768 - a + mul(a, -7651 + mul(a, 8277 + mul(a, -626)))
                };
                let log = |x: i32| {
                    let shift = 32 - x.leading_zeros() as i32;
                    let z = x << (15 - shift);
                    shift * 2048 + mul(z, mul(z, -2597) + 7932)
                };
                mul(
                    (n as i32 - 1) << 7,
                    log(cos(16384 - theta)) - log(cos(theta)),
                )
            }
        };
        (theta, bits - used, delta, inv)
    }
    // A two-dimensional codeword is terminal, even with spare bits.
    fn partition(
        &mut self,
        x: &mut [f64],
        bits: i32,
        lm: i32,
        blocks: usize,
        log: i32,
        low: &[f64],
    ) {
        let n = x.len();
        if n == 1 {
            x[0] = if self.remaining >= 8 {
                self.remaining -= 8;
                if self.r.raw(1) != 0 { -1. } else { 1. }
            } else {
                1.
            };
            return;
        }
        let max = (1..=40)
            .rev()
            .map(|i| cost(n, i))
            .find(|&v| v < 10000)
            .unwrap_or(0);
        if n > 2 && lm >= 0 && bits > max + 11 && n.is_multiple_of(2) {
            let half = n / 2;
            let (theta, budget, mut delta, _) =
                self.angle(half, bits, log - 8, false, blocks > 1, false);
            if blocks > 1 && theta > 0 && theta < 16384 {
                if theta > 8192 {
                    delta -= delta >> (5 - lm).max(1)
                } else {
                    delta = (delta + (half as i32 * 8 >> (6 - lm))).min(0)
                }
            }
            let a = ((budget - delta) / 2).clamp(0, budget.max(0));
            let b = budget - a;
            let t = theta as f64 * std::f64::consts::PI / 32768.;
            let (l, r) = x.split_at_mut(half);
            let (lo, hi) = if low.len() == n {
                low.split_at(half)
            } else {
                (&[][..], &[][..])
            };
            let part = |s: &mut Self, x: &mut [f64], b: i32, low: &[f64]| {
                s.partition(x, b, lm - 1, blocks.div_ceil(2), log - 8, low)
            };
            let before = self.remaining;
            if a >= b {
                part(self, l, a, lo);
                let extra = (a - before + self.remaining - 24).max(0);
                part(self, r, b + if theta == 0 { 0 } else { extra }, hi)
            } else {
                part(self, r, b, hi);
                let extra = (b - before + self.remaining - 24).max(0);
                part(self, l, a + if theta == 16384 { 0 } else { extra }, lo)
            }
            for v in l {
                *v *= t.cos()
            }
            for v in r {
                *v *= t.sin()
            }
        } else {
            self.vector(x, bits, blocks, low)
        }
    }
}

fn haar(x: &mut [f64], stride: usize) {
    for pair in x.chunks_exact_mut(stride * 2) {
        for i in 0..stride {
            let a = pair[i] * std::f64::consts::FRAC_1_SQRT_2;
            let b = pair[i + stride] * std::f64::consts::FRAC_1_SQRT_2;
            pair[i] = a + b;
            pair[i + stride] = a - b;
        }
    }
}
impl Shape<'_, '_> {
    fn band(
        &mut self,
        x: &mut [f64],
        bits: i32,
        lm: i32,
        blocks: usize,
        tf: i32,
        log: i32,
        low: &[f64],
    ) {
        let n = x.len();
        let mut b = blocks;
        let mut down = 0;
        if tf > 0 {
            b >>= tf
        } else {
            while down < -tf && n % (2 * b) == 0 {
                b *= 2;
                down += 1
            }
        }
        self.partition(x, bits, lm, b, log, low);
        if tf > 0 {
            b = blocks;
        }
        if b > 1 {
            let copy = x.to_vec();
            let width = n / b;
            let order: &[usize] = match b {
                2 => &[1, 0],
                4 => &[3, 0, 2, 1],
                8 => &[7, 0, 4, 3, 6, 1, 5, 2],
                _ => &[],
            };
            for j in 0..b {
                let src = if blocks == 1 && !order.is_empty() {
                    order[j]
                } else {
                    j
                };
                for k in 0..width {
                    x[k * b + j] = copy[src * width + k];
                }
            }
        }
        for _ in 0..down {
            b /= 2;
            haar(x, b)
        }
        for k in (0..tf).rev() {
            haar(x, 1 << k)
        }
    }
    fn pair(
        &mut self,
        l: &mut [f64],
        r: &mut [f64],
        bits: i32,
        lm: i32,
        blocks: usize,
        tf: i32,
        log: i32,
        low: &[f64],
        intensity: bool,
    ) {
        let n = l.len();
        if n == 1 {
            self.partition(l, 0, lm, 1, log, low);
            self.partition(r, 0, lm, 1, log, low);
            return;
        }
        let (theta, budget, delta, inv) = self.angle(n, bits, log, true, blocks > 1, intensity);
        let t = theta as f64 * std::f64::consts::PI / 32768.;
        if n == 2 {
            let side = if theta != 0 && theta != 16384 { 8 } else { 0 };
            self.remaining -= side;
            let sign = if side != 0 && self.r.raw(1) != 0 {
                -1.
            } else {
                1.
            };
            let (x, y) = if theta > 8192 {
                (&mut *r, &mut *l)
            } else {
                (&mut *l, &mut *r)
            };
            self.band(x, budget - side, lm, blocks, tf, log, low);
            y[0] = -sign * x[1];
            y[1] = sign * x[0];
        } else {
            let a = ((budget - delta) / 2).clamp(0, budget.max(0));
            let b = budget - a;
            let before = self.remaining;
            if a >= b {
                self.band(l, a, lm, blocks, tf, log, low);
                let extra = (a - before + self.remaining - 24).max(0);
                self.band(
                    r,
                    b + if theta == 0 { 0 } else { extra },
                    lm,
                    blocks,
                    tf,
                    log,
                    &[],
                );
            } else {
                self.band(r, b, lm, blocks, tf, log, &[]);
                let extra = (b - before + self.remaining - 24).max(0);
                self.band(
                    l,
                    a + if theta == 16384 { 0 } else { extra },
                    lm,
                    blocks,
                    tf,
                    log,
                    low,
                );
            }
        }
        for i in 0..n {
            let a = l[i] * t.cos();
            let b = r[i] * t.sin();
            l[i] = a - b;
            r[i] = a + b;
        }
        norm(l, 1.);
        norm(r, if inv { -1. } else { 1. });
    }
}

impl Layout {
    fn spectrum(&self, r: &mut Range, state: &mut Celt) -> [Vec<f64>; 2] {
        let n = 120 << self.lm;
        let mut spectra = [vec![0.; n], vec![0.; n]];
        let blocks = if self.transient { 1 << self.lm } else { 1 };
        let total = r.data.len() as i32 * 64 - self.anti;
        for (i, b) in self.bands.iter().enumerate().skip(self.start) {
            if b.fine > 0 {
                for e in &mut state.energy[..self.ch] {
                    e[i] += (r.raw(b.fine as usize) as f64 + 0.5) / (1 << b.fine) as f64 - 0.5
                }
            }
        }
        let mut balance = self.balance;
        let mut folded = [vec![0.; n], vec![0.; n]];
        let mut anchor = 0;
        let mut update = true;
        for i in self.start..self.end {
            let b = &self.bands[i];
            let left = total - r.frac() - 1;
            let bits = if i >= self.coded {
                0
            } else {
                (b.bits + balance / (self.coded - i).min(3) as i32).clamp(0, left.clamp(0, 16383))
            };
            let before = r.frac();
            let mut shape = Shape {
                r,
                spread: self.spread,
                remaining: left,
                seed: &mut state.seed,
            };
            let lo = B[i] << self.lm;
            let hi = B[i + 1] << self.lm;
            let log = LOG[i] + self.lm as i32 * 8;
            let [l, right] = &mut spectra;
            let width = hi - lo;
            let base = B[self.start] << self.lm;
            if lo >= width + base && (update || anchor == 0) {
                anchor = lo;
            }
            let source = |x: &[f64]| {
                if anchor != 0 && (self.spread != 3 || blocks > 1 || b.tf < 0) {
                    let from = anchor.saturating_sub(width).max(base);
                    x[from..from + width].to_vec()
                } else {
                    vec![]
                }
            };
            let low = source(&folded[0]);
            if self.ch == 1 || self.dual && i < self.intensity {
                shape.band(
                    &mut l[lo..hi],
                    bits / self.ch as i32,
                    self.lm as i32,
                    blocks,
                    b.tf,
                    log,
                    &low,
                );
                if self.ch == 2 {
                    let src = source(&folded[1]);
                    shape.band(
                        &mut right[lo..hi],
                        bits / 2,
                        self.lm as i32,
                        blocks,
                        b.tf,
                        log,
                        &src,
                    )
                }
            } else {
                shape.pair(
                    &mut l[lo..hi],
                    &mut right[lo..hi],
                    bits,
                    self.lm as i32,
                    blocks,
                    b.tf,
                    log,
                    &low,
                    i >= self.intensity,
                )
            }
            for c in 0..self.ch {
                for j in lo..hi {
                    folded[c][j] = spectra[c][j] * (width as f64).sqrt()
                }
            }
            update = bits > 8 * b.n;
            balance += b.bits + before - r.frac();
        }
        if self.anti != 0 {
            r.raw(1);
        }
        for priority in [false, true] {
            for (i, b) in self.bands.iter().enumerate().skip(self.start) {
                if b.priority == priority
                    && b.fine < 8
                    && r.tell() + self.ch as i32 <= r.data.len() as i32 * 8
                {
                    for e in &mut state.energy[..self.ch] {
                        e[i] += (r.raw(1) as f64 - 0.5) / (2 << b.fine) as f64
                    }
                }
            }
        }
        let means = [
            103., 100., 92., 85., 81., 77., 72., 70., 78., 75., 73., 71., 78., 74., 69., 72., 70.,
            74., 76., 71., 60.,
        ];
        for c in 0..self.ch {
            for i in self.start..self.end {
                let gain = 2f64.powf((state.energy[c][i] + means[i] / 16.).min(24.)) / 32768.;
                for x in &mut spectra[c][B[i] << self.lm..B[i + 1] << self.lm] {
                    *x *= gain
                }
            }
        }
        spectra
    }
}
pub(super) fn window(i: usize) -> f64 {
    let half = std::f64::consts::FRAC_PI_2;
    (half * (half * (i as f64 + 0.5) / 120.).sin().powi(2)).sin()
}
// Direct inverse MDCT. Cache each of the four fixed transforms once.
fn transform(freq: &[f64], blocks: usize, overlap: &mut Vec<f64>) -> Vec<f64> {
    use std::sync::OnceLock;
    static MATRIX: [OnceLock<Vec<f64>>; 4] = [const { OnceLock::new() }; 4];
    let n = freq.len() / blocks;
    let table = MATRIX[(n / 120).ilog2() as usize].get_or_init(|| {
        (0..n + 120)
            .flat_map(|i| {
                let phase = std::f64::consts::PI * (i as f64 + n as f64 - 59.5) / n as f64;
                (0..n).map(move |k| (phase * (k as f64 + 0.5)).cos())
            })
            .collect()
    });
    let mut out = vec![];
    overlap.resize(120, 0.);
    for b in 0..blocks {
        let x: Vec<_> = freq.iter().skip(b).step_by(blocks).copied().collect();
        for (i, row) in table.chunks_exact(n).enumerate() {
            let value = row.iter().zip(&x).map(|(a, b)| a * b).sum::<f64>();
            if i < 120 {
                out.push(value * window(i) + overlap[i])
            } else if i < n {
                out.push(value)
            } else {
                overlap[i - n] = value * window(n + 119 - i)
            }
        }
    }
    out
}
impl Pitch {
    fn predict(&self, history: &[f64]) -> f64 {
        if self.gain == 0. {
            return 0.;
        }
        let j = history.len() - self.period;
        let [a, b, c] = [
            [0.306640625, 0.2170410156, 0.1296386719],
            [0.4638671875, 0.2680664062, 0.],
            [0.7998046875, 0.1000976562, 0.],
        ][self.tap];
        self.gain
            * (a * history[j]
                + b * (history[j - 1] + history[j + 1])
                + c * (history[j - 2] + history[j + 2]))
    }
}
impl Celt {
    pub(super) fn frame(&mut self, toc: u8, data: &[u8]) -> Option<Vec<[f64; 2]>> {
        self.decode(toc, Range::new(data))
    }
    pub(super) fn decode(&mut self, toc: u8, mut r: Range) -> Option<Vec<[f64; 2]>> {
        let hybrid = toc < 128;
        let (start, end, lm) = if hybrid {
            (
                17,
                if toc & 16 == 0 { 19 } else { 21 },
                2 + ((toc >> 3) & 1) as usize,
            )
        } else {
            (
                0,
                [13, 17, 19, 21][(toc >> 5 & 3) as usize],
                (toc >> 3 & 3) as usize,
            )
        };
        let ch = 1 + usize::from(toc & 4 != 0);
        let mut layout = Layout::new(start, end, lm, ch);
        let budget = r.data.len() as i32 * 8;
        let silence = r.tell() >= budget || (!hybrid && r.flag(15));
        let mut pitch = Pitch::default();
        let spectra = if silence {
            self.energy = [[-28.; 21]; 2];
            [vec![0.; 120 << lm], vec![0.; 120 << lm]]
        } else {
            if !hybrid && r.tell() + 16 <= budget && r.flag(1) {
                let octave = r.uint(6) as usize;
                pitch.period = (16 << octave) + r.raw(4 + octave) as usize - 1;
                pitch.gain = 3. * (1. + r.raw(3) as f64) / 32.;
                if r.tell() + 2 <= budget {
                    pitch.tap = r.pdf(&[2, 1, 1]);
                }
            }
            if ch == 1 {
                for i in 0..21 {
                    self.energy[0][i] = self.energy[0][i].max(self.energy[1][i])
                }
            }
            layout.energies(&mut r, &mut self.energy);
            layout.allocate(&mut r);
            let x = layout.spectrum(&mut r, self);
            if ch == 1 {
                self.energy[1] = self.energy[0]
            }
            x
        };
        self.seed = r.range;
        let mut out = vec![[0.; 2]; 120 << lm];
        for c in 0..ch {
            let samples = transform(
                &spectra[c],
                if layout.transient { 1 << lm } else { 1 },
                &mut self.overlap[c],
            );
            let hist = &mut self.history[c];
            hist.resize(1024, 0.);
            for (i, x) in samples.into_iter().enumerate() {
                let (p, q) = if i < 120 {
                    (self.pitch[0], self.pitch[1])
                } else {
                    (self.pitch[1], pitch)
                };
                let w = if i >= 240 {
                    1.
                } else {
                    window(i % 120).powi(2)
                };
                let y = x + p.predict(hist) * (1. - w) + q.predict(hist) * w;
                hist.push(y);
                self.mem[c] = y + 0.8500061035 * self.mem[c];
                if !self.mem[c].is_finite() {
                    return None;
                }
                out[i][c] = self.mem[c];
            }
            hist.drain(..hist.len() - 1024);
        }
        if ch == 1 {
            for x in &mut out {
                x[1] = x[0]
            }
            self.mem[1] = self.mem[0];
            self.history[1] = self.history[0].clone();
            self.overlap[1] = self.overlap[0].clone();
        }
        self.pitch = [if lm == 0 { self.pitch[1] } else { pitch }, pitch];
        Some(out)
    }
}

#[test]
fn synthetic_packet_ranges() {
    // Independently encoded noise and stereo oscillators. Expected range
    // values were read through the reference decoder's public test API.
    let vectors: &[(u32, &[u8])] = &[
        (
            0x1794b500,
            &[
                240, 17, 108, 118, 55, 128, 59, 160, 144, 92, 170, 37, 225, 148, 29, 101, 88, 215,
                71, 82, 26, 95, 185, 144, 230, 218, 181, 181, 72, 176, 98, 228, 104, 28, 129, 205,
                210, 60, 4, 158, 39, 162, 130, 56, 226, 132, 46, 110, 11, 26, 97, 163, 11, 254, 98,
                18, 211, 18, 42, 29, 156, 212, 142, 42, 38,
            ],
        ),
        (
            0x76a45800,
            &[
                224, 36, 148, 205, 117, 14, 179, 75, 111, 76, 144, 61, 15, 226, 91, 25, 42, 72,
                155, 185, 86, 174, 53, 207, 38,
            ],
        ),
        (
            0x108e700,
            &[
                244, 216, 226, 87, 140, 241, 6, 196, 94, 37, 222, 26, 235, 203, 6, 213, 186, 144,
                91, 34, 173, 130, 86, 218, 5, 40, 177, 97, 131, 30, 140, 80, 107, 42, 100, 250,
                104, 5, 11, 223, 163, 115, 207, 239, 187, 51, 14, 211, 155, 176, 94, 125, 163, 221,
                10, 0, 12, 219, 211, 126, 156, 232, 178, 155, 166, 42, 136, 97, 195, 163, 77, 120,
                237, 238, 185, 223, 29, 131, 170, 36, 149, 174, 33, 37, 58, 192, 197, 92, 238, 2,
                213, 79, 245, 144, 161, 18, 40, 208, 92, 242, 150, 203,
            ],
        ),
    ];
    for &(expected, packet) in vectors {
        let mut state = Celt::default();
        let samples = state.frame(packet[0], &packet[1..]).unwrap();
        assert_eq!(state.seed, expected);
        assert_eq!(samples.len(), 120 << ((packet[0] >> 3) & 3));
        assert!(samples.iter().flatten().all(|v| v.is_finite()));
    }
}
