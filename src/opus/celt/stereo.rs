//! Adjust CELT time resolution and reconstruct coupled stereo bands.

use super::*;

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
// Reorder between coefficients of interleaved short blocks and whole blocks.
// Blocks split off a long transform are in order of increasing sequency.
fn shuffle(x: &mut [f64], b: usize, natural: bool, split: bool) {
    let copy = x.to_vec();
    let width = x.len() / b;
    let order: &[usize] = match b {
        2 => &[1, 0],
        4 => &[3, 0, 2, 1],
        8 => &[7, 0, 4, 3, 6, 1, 5, 2],
        _ => &[],
    };
    for j in 0..b {
        let block = if natural || order.is_empty() {
            j
        } else {
            order[j]
        };
        for k in 0..width {
            if split {
                x[block * width + k] = copy[k * b + j]
            } else {
                x[k * b + j] = copy[block * width + k]
            }
        }
    }
}
impl Shape<'_, '_> {
    pub(super) fn band(&mut self, x: &mut [f64], plan: Plan) -> u32 {
        let Plan {
            blocks,
            tf,
            low,
            mut fill,
            ..
        } = plan;
        let n = x.len();
        if n == 1 {
            return self.partition(x, Plan { blocks: 1, ..plan });
        }
        let mut low = low.to_vec();
        let mut b = blocks;
        let mut down = 0;
        for k in 0..tf {
            haar(&mut low, 1 << k);
            // One bit for each pair of blocks.
            fill = (0..8).fold(0, |m, i| m | u32::from(fill >> (2 * i) & 3 != 0) << i);
            b /= 2;
        }
        while down < -tf && n.is_multiple_of(2 * b) {
            haar(&mut low, b);
            fill |= fill << b;
            b *= 2;
            down += 1
        }
        let total = b << tf.max(0);
        if b > 1 && !low.is_empty() {
            shuffle(&mut low, total, blocks > 1, true)
        }
        let mut mask = self.partition(
            x,
            Plan {
                blocks: b,
                low: &low,
                fill,
                ..plan
            },
        );
        if b > 1 {
            shuffle(x, total, blocks > 1, false)
        }
        for _ in 0..down {
            b /= 2;
            mask |= mask >> b;
            haar(x, b)
        }
        for k in 0..tf {
            mask = (0..8).fold(0, |m, i| m | ((mask >> i & 1) * 3) << (2 * i));
            haar(x, 1 << k)
        }
        mask & ((1 << blocks) - 1)
    }
    /// `keep` receives the shape which later bands may repeat.

    pub(super) fn pair(
        &mut self,
        channels: (&mut [f64], &mut [f64]),
        plan: Plan,
        intensity: bool,
        keep: &mut [f64],
    ) -> u32 {
        let (l, r) = channels;
        let n = l.len();
        if n == 1 {
            let one = Plan {
                bits: 0,
                blocks: 1,
                ..plan
            };
            self.partition(l, one);
            self.partition(r, one);
            keep.copy_from_slice(l);
            return 1;
        }
        let (theta, budget, delta, inv) = self.angle(n, plan, true, intensity);
        let t = theta as f64 * std::f64::consts::PI / 32768.;
        let plan = Plan {
            bits: budget,
            ..plan
        };
        let mask = if n == 2 {
            self.orthogonal((l, r), plan, theta, keep)
        } else {
            let mask = self.mid_side((l, r), plan, theta, delta);
            keep.copy_from_slice(l);
            mask
        };
        for i in 0..n {
            let a = l[i] * t.cos();
            let b = r[i] * t.sin();
            l[i] = a - b;
            r[i] = a + b;
        }
        norm(l, 1.);
        norm(r, if inv { -1. } else { 1. });
        mask
    }

    fn orthogonal(
        &mut self,
        channels: (&mut [f64], &mut [f64]),
        plan: Plan,
        theta: i32,
        keep: &mut [f64],
    ) -> u32 {
        let (l, r) = channels;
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

        let mask = self.band(
            x,
            Plan {
                bits: plan.bits - side,
                ..plan
            },
        );
        keep.copy_from_slice(x);
        y[0] = -sign * x[1];
        y[1] = sign * x[0];

        mask
    }
    fn mid_side(
        &mut self,
        channels: (&mut [f64], &mut [f64]),
        plan: Plan,
        theta: i32,
        delta: i32,
    ) -> u32 {
        let (l, r) = channels;
        let budget = plan.bits;
        let mut mask;
        let fill = plan.fill;
        let a = ((budget - delta) / 2).clamp(0, budget.max(0));
        let b = budget - a;
        let before = self.remaining;
        // Only the middle channel is ever filled from below.
        let fill = if theta == 16384 { 0 } else { fill };
        if a >= b {
            mask = self.band(
                l,
                Plan {
                    bits: a,
                    fill,
                    ..plan
                },
            );
            let extra = (a - before + self.remaining - 24).max(0);
            let b = b + if theta == 0 { 0 } else { extra };
            mask |= self.band(
                r,
                Plan {
                    bits: b,
                    low: &[],
                    fill: 0,
                    ..plan
                },
            );
        } else {
            mask = self.band(
                r,
                Plan {
                    bits: b,
                    low: &[],
                    fill: 0,
                    ..plan
                },
            );
            let extra = (b - before + self.remaining - 24).max(0);
            let a = a + if theta == 16384 { 0 } else { extra };
            mask |= self.band(
                l,
                Plan {
                    bits: a,
                    fill,
                    ..plan
                },
            );
        }

        mask
    }
}
