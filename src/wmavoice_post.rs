// Original approximation to the optional speech enhancement stage.
// Estimate a causal Wiener filter from each block's synthesis envelope.
// Pitch enhancement precedes LPC synthesis. The Wiener filter operates
// on the output only. Neither modifies the adaptive excitation history.
const TAPS: usize = 24;

#[derive(Clone)]
pub(super) struct Post {
    strength: f64,
    tilt: bool,
    high_pass: bool,
    history: [f64; TAPS],
    previous: f64,
    hp: [f64; 2],
    gain: f64,
}

impl Post {
    pub(super) fn new(flags: usize) -> Option<Self> {
        (flags & 1 != 0).then_some(Self {
            strength: ((flags >> 2) & 15) as f64,
            tilt: flags & 64 != 0,
            high_pass: (flags >> 7) & 15 >= 9,
            history: [0.; TAPS],
            previous: 0.,
            hp: [0.; 2],
            gain: 0.,
        })
    }

    fn kernel(&self, a: &[f64], fixed: bool) -> [f64; TAPS] {
        // Expand the bandwidth to keep narrow resonances from dominating
        // the covariance. A finite impulse response also bounds the work.
        let mut damped = [0.; 16];
        let damping = if fixed {
            0.86 + 0.007 * self.strength
        } else {
            0.9
        };
        let mut weight = damping;
        for (d, &c) in damped.iter_mut().zip(a) {
            *d = c * weight;
            weight *= damping;
        }
        let mut impulse = [0.; 80];
        impulse[0] = 1.;
        for n in 1..impulse.len() {
            impulse[n] = -damped[..n.min(a.len())]
                .iter()
                .zip(impulse[..n].iter().rev())
                .map(|(c, x)| c * x)
                .sum::<f64>();
        }
        let mut r: [f64; TAPS] =
            std::array::from_fn(|lag| impulse[lag..].iter().zip(impulse).map(|(x, y)| x * y).sum());
        // Relative noise power curve fitted to synthetic fixed speech.
        let noise = r[0]
            * if fixed {
                0.01 + self.strength * (0.03 + 0.0018 * self.strength)
            } else {
                0.015 + self.strength * (0.024 + 0.0027 * self.strength)
            };
        r[0] += noise;
        // Solve (R + noise I) b = R e0 via the first inverse column.
        // Levinson recursion gives that column as predictor / error.
        let mut b = [0.; TAPS];
        b[0] = 1.;
        let mut error = r[0];
        for i in 1..TAPS {
            let k = -b[..i]
                .iter()
                .zip(r[1..=i].iter().rev())
                .map(|(p, q)| p * q)
                .sum::<f64>()
                / error;
            let prev = b;
            for j in 1..=i {
                b[j] += k * prev[i - j];
            }
            error *= 1. - k * k;
        }
        for v in &mut b {
            *v *= -noise / error;
        }
        b[0] += 1.;
        b
    }

    pub(super) fn apply(&mut self, a: &[f64], samples: &mut [f64], fixed: bool) {
        // Comfort noise bypasses speech denoising. Advance the delay line
        // so returning to speech never reuses stale history.
        let comfort = samples.len() == 160;
        let b = if comfort {
            let mut identity = [0.; TAPS];
            identity[0] = 1.;
            identity
        } else {
            self.kernel(a, fixed)
        };
        let tilt = if comfort || !self.tilt {
            0.
        } else if fixed {
            // Adapt the tilt to the first two filter taps. A fixed tilt
            // overemphasizes low frequencies on flatter envelopes.
            (0.11 + 0.013 * self.strength + 0.15 * b[1] / b[0].max(1e-12)).clamp(0., 0.5)
        } else {
            // Pitch reinforcement already boosts the low harmonics. Limit
            // additional low-pass smoothing at high enhancement strengths.
            0.1 + 0.012 * self.strength
        };
        let mut before = 0.;
        let mut after = 0.;
        for x in &mut *samples {
            before += *x * *x;
            self.history.rotate_right(1);
            self.history[0] = *x;
            let y = b.iter().zip(&self.history).map(|(c, z)| c * z).sum::<f64>();
            *x = y + tilt * (self.previous - y);
            self.previous = y;
            after += *x * *x;
        }
        let target = ((before + 1e-20) / (after + 1e-20)).sqrt().clamp(0.5, 3.);
        // Fixed speech benefits from gain smoothing over nearly one
        // frame. Keep faster tracking for short adaptive pulse blocks.
        let speed = if comfort {
            0.01
        } else if fixed {
            1. / 150.
        } else {
            0.05
        };
        for x in samples {
            self.gain += speed * (target - self.gain);
            *x *= self.gain;
            if self.high_pass {
                // Two-pole response estimated from paired mode 0/9 probes.
                let y = 0.939806 * *x + self.hp[0];
                self.hp[0] = self.hp[1] - 1.879579 * *x + 1.933069 * y;
                self.hp[1] = 0.939801 * *x - 0.935888 * y;
                *x = y;
            }
        }
    }
}

// Estimate the delay around the first pitch in the frame, independently
// for each 80-sample half. A negative correlation cannot win. Limit the
// delayed contribution and normalize so a constant input stays constant.
pub(super) fn enhance_pitch(
    source: &[f64; super::HISTORY + 160],
    pitch: usize,
    radius: usize,
    mix: f64,
    output: &mut [f64; 160],
) {
    for (half, block) in output.chunks_exact_mut(80).enumerate() {
        let start = super::HISTORY + half * 80;
        let first = pitch.saturating_sub(radius).max(1);
        let last = (pitch + radius).min(super::HISTORY);
        let mut best = 0.;
        let mut delay = 0;
        for lag in first..=last {
            let dot = block
                .iter()
                .zip(&source[start - lag..])
                .map(|(x, y)| x * y)
                .sum::<f64>();
            if dot > best {
                best = dot;
                delay = lag;
            }
        }
        if delay == 0 {
            continue;
        }
        let past = &source[start - delay..start - delay + 80];
        let energy = past.iter().map(|x| x * x).sum::<f64>();
        let gain = 0.6 * (best / energy.max(1e-24)).min(1.);
        let blend = mix * gain / (1. + gain);
        // Restore half the change in RMS level. Full normalization
        // overcompensates on some pulse trains. The positive correlation
        // and bounded blend keep the output away from cancellation.
        let mut before = 0.;
        let mut after = 0.;
        for (x, y) in block.iter_mut().zip(past) {
            before += *x * *x;
            *x += blend * (y - *x);
            after += *x * *x;
        }
        if after > 1e-20 {
            let scale = 0.5 * (1. + (before / after).sqrt());
            for x in block {
                *x *= scale;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::enhance_pitch;
    use crate::wmavoice::HISTORY;

    #[test]
    fn pitch_blend_uses_unmodified_history_and_independent_half_frames() {
        let mut source = [0.; HISTORY + 160];
        source[HISTORY - 80..HISTORY].fill(1.);
        source[HISTORY..HISTORY + 80].fill(2.);
        source[HISTORY + 80..].fill(1.);
        let mut out = [0.; 160];
        out.copy_from_slice(&source[HISTORY..]);
        let dry = out;
        enhance_pitch(&source, 80, 0, 0., &mut out);
        assert_eq!(out, dry);
        enhance_pitch(&source, 80, 0, 1., &mut out);
        // The two unnormalized levels are 1.625 and 1.6/1.3. The
        // correction moves each halfway toward its original level.
        assert!(out[..80].iter().all(|x| (x - 1.8125).abs() < 1e-12));
        assert!(
            out[80..]
                .iter()
                .all(|x| (x - (1. + 1.6 / 1.3) * 0.5).abs() < 1e-12)
        );
    }

    #[test]
    fn pitch_search_handles_silence_opposite_polarity_and_extreme_lags() {
        for pitch in [1, HISTORY] {
            let mut out = [0.; 160];
            enhance_pitch(&[0.; HISTORY + 160], pitch, 9, 1., &mut out);
            assert_eq!(out, [0.; 160]);
        }
        let mut source = [-1.; HISTORY + 160];
        source[HISTORY..].fill(1.);
        let mut out = [1.; 160];
        enhance_pitch(&source, 170, 9, 1., &mut out);
        assert_eq!(out, [1.; 160]);
    }
}
