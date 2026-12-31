//! Decode pulse vectors and split large CELT partitions recursively.

use super::*;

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
    for i in (0..len.saturating_sub(2 * step)).rev() {
        turn(i)
    }
}
impl Shape<'_, '_> {
    /// The result has a bit for every short block with a nonzero shape, and
    /// `fill` has one for every such block of the folding source.
    fn vector(&mut self, x: &mut [f64], plan: Plan) -> u32 {
        let Plan { bits, blocks, .. } = plan;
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
            return self.fold(x, plan);
        }
        self.pulse_vector(x, k);
        let mask = x
            .chunks_exact(n / blocks)
            .enumerate()
            .fold(0, |m, (i, part)| {
                m | u32::from(part.iter().any(|&v| v != 0.)) << i
            });
        norm(x, 1.);

        self.spread(x, k, blocks);
        mask
    }
    fn fold(&mut self, x: &mut [f64], plan: Plan) -> u32 {
        let n = x.len();
        let Plan {
            fill, low, blocks, ..
        } = plan;
        let all = (1 << blocks) - 1;
        if fill & all == 0 {
            x.fill(0.);
            return 0;
        }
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
                (*self.seed as i32 >> 20) as f64
            };
        }
        norm(x, 1.);

        if low.len() == n { fill & all } else { all }
    }
    fn pulse_vector(&mut self, x: &mut [f64], k: usize) {
        let n = x.len();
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
    }
    fn spread(&self, x: &mut [f64], k: usize, blocks: usize) {
        let n = x.len();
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
    fn stereo_index(&mut self, q: u32) -> u32 {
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
    }
    fn triangular_index(&mut self, q: u32) -> u32 {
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
    }
    fn angle_delta(n: usize, theta: i32) -> i32 {
        match theta {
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
        }
    }
    fn levels(n: usize, bits: i32, log: i32, stereo: bool) -> u32 {
        let den = 2 * n as i32 - 1 - i32::from(stereo && n == 2);
        let offset = log / 2 - if stereo && n == 2 { 16 } else { 4 };
        let qb = ((bits + den * offset) / den).min(bits - log - 32).min(64);

        if qb < 4 {
            1
        } else {
            (((2f64.powf(qb as f64 / 8.) / 2.).round() as u32) * 2).min(256)
        }
    }
    fn angle_index(&mut self, n: usize, q: u32, stereo: bool, blocks: usize) -> i32 {
        let index = if stereo && n > 2 {
            self.stereo_index(q)
        } else if blocks > 1 || stereo {
            self.r.uint(q + 1)
        } else {
            self.triangular_index(q)
        };
        (index * 16384 / q) as i32
    }
    pub(super) fn angle(
        &mut self,
        n: usize,
        plan: Plan,
        stereo: bool,
        intensity: bool,
    ) -> (i32, i32, i32, bool) {
        let Plan {
            bits, log, blocks, ..
        } = plan;
        let q = if intensity {
            1
        } else {
            Self::levels(n, bits, log, stereo)
        };
        let before = self.r.frac();
        let mut inv = false;
        let theta = if q == 1 {
            if stereo && bits > 16 && self.remaining > 16 {
                inv = self.r.flag(2)
            }
            0
        } else {
            self.angle_index(n, q, stereo, blocks)
        };
        let used = self.r.frac() - before;
        self.remaining -= used;

        (theta, bits - used, Self::angle_delta(n, theta), inv)
    }

    pub(super) fn partition(&mut self, x: &mut [f64], plan: Plan) -> u32 {
        let n = x.len();
        if n == 1 {
            x[0] = if self.remaining >= 8 {
                self.remaining -= 8;
                if self.r.raw(1) != 0 { -1. } else { 1. }
            } else {
                1.
            };
            return 1;
        }
        let max = (1..=40)
            .rev()
            .map(|i| cost(n, i))
            .find(|&v| v < 10000)
            .unwrap_or(0);

        // A two-dimensional codeword is terminal, even with spare bits.
        if n > 2 && plan.lm >= 0 && plan.bits > max + 11 && n.is_multiple_of(2) {
            self.split(x, plan)
        } else {
            self.vector(x, plan)
        }
    }
}
impl<'a> Plan<'a> {
    fn branch(self, low: &'a [f64], bits: i32, fill: u32) -> Self {
        Self {
            lm: self.lm - 1,
            blocks: self.blocks.div_ceil(2),
            log: self.log - 8,
            low,
            bits,
            fill,
            ..self
        }
    }
    fn children(self, n: usize, budget: i32, delta: i32, theta: i32) -> (Self, Self) {
        let mut fill = self.fill;
        let low = self.low;
        let blocks = self.blocks;
        let half = n / 2;
        if blocks == 1 {
            fill |= fill << 1
        }
        let inner = blocks.div_ceil(2);
        let a = ((budget - delta) / 2).clamp(0, budget.max(0));
        let b = budget - a;
        let (lo, hi) = if low.len() == n {
            low.split_at(half)
        } else {
            (&[][..], &[][..])
        };
        let ones = (1 << inner) - 1;
        match theta {
            0 => fill &= ones,
            16384 => fill &= ones << inner,
            _ => (),
        }

        (self.branch(lo, a, fill), self.branch(hi, b, fill >> inner))
    }
    fn adjust(self, theta: i32, half: usize, mut delta: i32) -> i32 {
        let (blocks, lm) = (self.blocks, self.lm);
        if blocks > 1 && theta > 0 && theta < 16384 {
            if theta > 8192 {
                delta -= delta >> (5 - lm).max(1)
            } else {
                delta = (delta + ((half as i32 * 8) >> (6 - lm))).min(0)
            }
        }

        delta
    }
}
impl Shape<'_, '_> {
    fn split(&mut self, x: &mut [f64], plan: Plan) -> u32 {
        let n = x.len();
        let half = n / 2;
        let mut inner = plan;
        inner.log -= 8;
        let (theta, budget, delta, _) = self.angle(half, inner, false, false);
        let delta = plan.adjust(theta, half, delta);
        let children = plan.children(n, budget, delta, theta);
        let t = theta as f64 * std::f64::consts::PI / 32768.;
        let (l, r) = x.split_at_mut(half);

        let mask = self.halves((l, r), children, theta, plan.blocks / 2);
        for v in l {
            *v *= t.cos()
        }
        for v in r {
            *v *= t.sin()
        }
        mask
    }
    fn halves(
        &mut self,
        channels: (&mut [f64], &mut [f64]),
        plans: (Plan, Plan),
        theta: i32,
        shift: usize,
    ) -> u32 {
        let (l, r) = channels;
        let (mut lo, mut hi) = plans;
        let before = self.remaining;
        if lo.bits >= hi.bits {
            let mask = self.partition(l, lo);
            if theta != 0 {
                hi.bits += (lo.bits - before + self.remaining - 24).max(0);
            }
            mask | self.partition(r, hi) << shift
        } else {
            let mask = self.partition(r, hi) << shift;
            if theta != 16384 {
                lo.bits += (hi.bits - before + self.remaining - 24).max(0);
            }
            mask | self.partition(l, lo)
        }
    }
}
