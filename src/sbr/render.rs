//! Predict, limit and synthesize the upper SBR frequency bands.

use super::*;

struct Frame<'a> {
    h: &'a Header,
    d: &'a Data,
    slots: Vec<Slot>,
    predictors: Vec<[Complex; 2]>,
    limits: Vec<usize>,
}
struct Envelope {
    power: [f64; 64],
    tones: [bool; 64],
    params: Slot,
    sine: [f64; 64],
    attack: bool,
    env: usize,
}

impl Header {
    fn limits(&self) -> Vec<usize> {
        let h = self;
        let kx = h.high[0];
        let k2 = *h.high.last().unwrap();
        // Merge low-resolution borders and patch boundaries into limiter bands.
        let mut limits = vec![kx];
        if h.limiter != 0 {
            let spacing = [0., 1.327152, 1.185093, 1.119872][h.limiter];
            for k in kx + 1..k2 {
                let patch = h.source[k] != h.source[k - 1] + 1;
                if patch
                    || (h.low.contains(&k)
                        && k as f64 >= *limits.last().unwrap() as f64 * spacing
                        && k2 as f64 >= k as f64 * spacing)
                {
                    limits.push(k)
                }
            }
        }
        limits.push(k2);

        limits
    }
}
impl Bank {
    fn bandwidth(&mut self, d: &Data) {
        self.bw.resize(d.grid.inverse.len(), 0.);
        self.mode.resize(d.grid.inverse.len(), 0);
        for (i, &mode) in d.grid.inverse.iter().enumerate() {
            let target = match (self.mode[i], mode) {
                (1, 0) | (0, 1) => 0.6,
                (_, 0) => 0.,
                (_, 1) => 0.75,
                (_, 2) => 0.9,
                _ => 0.98,
            };
            let old = self.bw[i];
            let next = old + (target - old) * if target < old { 0.75 } else { 0.90625 };
            self.bw[i] = if next < 1. / 64. { 0. } else { next };
            self.mode[i] = mode
        }
    }
    pub(super) fn render(
        &mut self,
        h: &Header,
        d: &Data,
        ch: usize,
        core: &[[f32; 2]],
    ) -> Vec<Slot> {
        self.tail.resize(8, [[0.; 2]; 64]);
        let mut slots = std::mem::take(&mut self.tail);
        for p in core.as_chunks::<32>().0 {
            slots.push(self.analysis(p, ch))
        }
        self.tail = slots[32..].to_vec();
        let mut y = slots[2..].to_vec();
        let kx = h.high[0];
        for s in &mut y {
            s[kx..].fill([0.; 2])
        }
        for (t, s) in self.carry.iter().take(d.grid.edges[0]).enumerate() {
            y[t] = *s
        }

        self.bandwidth(d);
        let frame = Frame {
            h,
            d,
            predictors: (0..kx).map(|k| predict(&slots, k)).collect(),
            slots,
            limits: h.limits(),
        };
        self.previous_tones.resize(64, false);
        for (env, range) in d.grid.edges.windows(2).enumerate() {
            let mut bands = frame.predict(self, env, &mut y);
            bands.gains(&frame);
            bands.limit(&frame);
            self.synthesize(&mut y, range, h, &bands);
        }
        self.previous_tones.copy_from_slice(&d.tone);
        self.attack = d.grid.attack == Some(d.grid.fine.len());
        self.clock += 32;
        self.carry = y[32..].to_vec();
        y
    }

    fn smooth(&self, k: usize) -> Complex {
        let mut coeff = [0.; 2];
        for (i, w) in [
            0.333333333,
            0.301502832,
            0.218169499,
            0.115163834,
            0.031830501,
        ]
        .into_iter()
        .enumerate()
        {
            let old = self.smoothing[i.min(self.smoothing.len() - 1)][k];
            for j in 0..2 {
                coeff[j] += old[j] * w
            }
        }

        coeff
    }
    fn synthesize(&mut self, y: &mut [Slot], range: &[usize], h: &Header, bands: &Envelope) {
        let Envelope {
            params,
            tones,
            sine,
            ..
        } = bands;
        let attack = bands.attack;
        let kx = h.high[0];
        let k2 = *h.high.last().unwrap();
        for (t, slot) in y.iter_mut().enumerate().take(range[1]).skip(range[0]) {
            self.smoothing.push_front(*params);
            self.smoothing.truncate(5);
            let phase = (t + self.clock) % 4;
            for k in kx..k2 {
                self.seed = (self.seed + 1) % 512;
                let coeff = if h.smooth && !attack {
                    self.smooth(k)
                } else {
                    params[k]
                };
                slot[k] = scale(slot[k], coeff[0]);
                if tones[k] {
                    let j = phase % 2;
                    let positive = (phase / 2 + j * k).is_multiple_of(2);
                    slot[k][j] += sine[k] * if positive { 1. } else { -1. };
                } else if !attack {
                    for (sample, n) in slot[k].iter_mut().zip(crate::qmf::NOISE[self.seed]) {
                        *sample += coeff[1] * n;
                    }
                }
            }
        }
    }
}

impl Frame<'_> {
    fn predict(&self, bank: &Bank, env: usize, y: &mut [Slot]) -> Envelope {
        let (h, d) = (self.h, self.d);
        let range = &d.grid.edges[env..env + 2];
        let slots = &self.slots;
        let predictors = &self.predictors;
        let kx = h.high[0];
        let k2 = *h.high.last().unwrap();
        let attack = d.grid.attack == Some(env) || env == 0 && bank.attack;
        let mut power = [0.; 64];
        let mut tones = [false; 64];
        for k in kx..k2 {
            tones[k] = d.tone[k] && (bank.previous_tones[k] || env >= d.grid.attack.unwrap_or(0));
            let src = h.source[k];
            let bw = bank.bw[h.noise.partition_point(|&v| v <= k) - 1];
            let [p, q] = predictors[src];
            for t in range[0]..range[1] {
                y[t][k] = sub(
                    sub(slots[t + 2][src], scale(mul(p, slots[t + 1][src]), bw)),
                    scale(mul(q, slots[t][src]), bw * bw),
                );
                power[k] += norm(y[t][k]);
            }
            power[k] /= (range[1] - range[0]) as f64;
        }

        Envelope {
            power,
            tones,
            params: [[0.; 2]; 64],
            sine: [0.; 64],
            attack,
            env,
        }
    }
}
impl Envelope {
    fn gains(&mut self, frame: &Frame) {
        let (h, d, env) = (frame.h, frame.d, self.env);
        let power = &mut self.power;
        let noise = &d.noise[usize::from(env >= d.grid.split)];
        let bands = if d.grid.fine[env] { &h.high } else { &h.low };
        for pair in bands.windows(2) {
            let bins = pair[0]..pair[1];
            if !h.interp {
                let avg = power[bins.clone()].iter().sum::<f64>() / bins.len() as f64;
                power[bins.clone()].fill(avg)
            }
            let harmonic = self.tones[bins.clone()].contains(&true);

            for k in bins {
                let e = d.energy[env][k].min(1e13);
                let tonal = e / (1. + noise[k]);
                let floor = tonal * noise[k];
                let signal = if harmonic {
                    floor
                } else if self.attack {
                    e
                } else {
                    tonal
                };
                self.params[k] = [(signal / (1. + power[k])).sqrt(), floor.sqrt()];
                if self.tones[k] {
                    self.sine[k] = tonal.sqrt()
                }
            }
        }
    }

    fn limit(&mut self, frame: &Frame) {
        let (h, d, env) = (frame.h, frame.d, self.env);
        for pair in frame.limits.windows(2) {
            let bins = pair[0]..pair[1];
            let power = &self.power;
            let target = bins
                .clone()
                .map(|k| d.energy[env][k].min(1e13))
                .sum::<f64>();
            let current = power[bins.clone()].iter().sum::<f64>();
            let cap = [0.70794578, 1., 1.41253754, 1e10][h.gain]
                * ((target + 1e-12) / (current + 1e-12)).sqrt();

            let actual = self.cap(bins.clone(), cap);
            let factor = ((target + 1e-12) / (actual + 1e-12)).sqrt().min(1.58489319);
            for k in bins {
                self.params[k] = scale(self.params[k], factor);
                self.sine[k] *= factor
            }
        }
    }
    fn cap(&mut self, bins: std::ops::Range<usize>, cap: f64) -> f64 {
        let Envelope {
            params,
            tones,
            sine,
            power,
            ..
        } = self;
        let attack = self.attack;
        let mut actual = 0.;
        for k in bins {
            let [g, q] = params[k];
            if g > cap {
                params[k] = [cap, q * cap / g]
            }
            actual += power[k] * params[k][0].powi(2) + sine[k] * sine[k];
            if !attack && !tones[k] {
                actual += params[k][1].powi(2)
            }
        }

        actual
    }
}
