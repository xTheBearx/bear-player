// WMA Voice enhancement operates on 80-sample halves after LPC synthesis.
// Transform conventions and experimental reference measurements are in DECODERS.md.
use super::Kind;
use std::{f64::consts::PI, sync::LazyLock};
const TAPS: usize = 47;
#[derive(Clone)]
pub(super) struct Post {
    min_pitch: usize,
    max_pitch: usize,
    strength: usize,
    tilt: bool,
    high_pass: bool,
    hp: [f64; 2],
    gain: f64,
    tail: [f64; TAPS],
    past: [f64; 16],
    synth: [f64; 16],
    white: [f64; super::HISTORY + 80],
}
struct Grid {
    trig: [(f64, f64); 128],
    cos: [f64; 126],
    sin: [f64; 130],
    power: [[f64; 64]; 12],
}
static GRID: LazyLock<Grid> = LazyLock::new(|| Grid {
    trig: std::array::from_fn(|n| (PI * n as f64 / 64.).sin_cos()),
    cos: std::array::from_fn(|n| (PI * n as f64 / 63.).cos()),
    sin: std::array::from_fn(|n| (PI * n as f64 / 65.).sin()),
    power: std::array::from_fn(|i| {
        std::array::from_fn(|j| ((j as f64 + 6.9) / 64.).powf(0.025 * (i + 1) as f64))
    }),
});
fn tilt(a: &[f64]) -> f64 {
    (a[0] + a.windows(2).map(|v| v[0] * v[1]).sum::<f64>())
        / (1. + a.iter().map(|v| v * v).sum::<f64>())
}
fn adjust(a: &mut [f64], t: f64) {
    for i in (1..a.len()).rev() {
        a[i] -= t * a[i - 1]
    }
}
impl Post {
    pub(super) fn new(flags: usize, rate: usize) -> Option<Self> {
        (flags & 1 != 0).then_some(Self {
            min_pitch: rate / 400,
            max_pitch: (rate * 185 + 5000) / 10000,
            strength: (flags >> 2) & 15,
            tilt: flags & 64 != 0,
            high_pass: (flags >> 7) & 15 > 8,
            hp: [0.; 2],
            gain: 0.,
            tail: [0.; TAPS],
            past: [0.; 16],
            synth: [0.; 16],
            white: [0.; super::HISTORY + 80],
        })
    }
    fn spectrum(a: &[f64]) -> [f64; 65] {
        let grid = &*GRID;
        let mut v = [0.; 18];
        v[0] = 1.;
        v[1..=a.len()].copy_from_slice(a);
        adjust(&mut v, 0.7 * tilt(a));
        // Sample the log power of the tilted LPC polynomial. The measured
        // packed-spectrum convention uses the real part of bin 32 for
        // entry 64 in both directions.
        let mut spec = [0.; 65];
        for (k, bin) in spec.iter_mut().enumerate() {
            let mut re = 0.;
            let mut im = 0.;
            for (i, &x) in v.iter().enumerate() {
                let (s, c) = grid.trig[(if k == 64 { 32 } else { k }) * i % 128];
                re += c * x;
                im += s * x;
            }
            *bin = (re * re + if k == 64 { 0. } else { im * im })
                .max(1e-30)
                .log10();
        }
        spec
    }
    fn magnitude(&self, spec: &mut [f64; 65], fixed: bool) -> [f64; 65] {
        let grid = &*GRID;
        let max = spec.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let range = (max - spec.iter().copied().fold(f64::INFINITY, f64::min)).max(1e-12);
        let scale = range * 5. / if fixed { 13. } else { 14.7 };
        let mut mag = [0.; 65];
        for (i, x) in spec.iter_mut().enumerate() {
            let row = (((max - *x) * 64. / range - 1.).round_ties_even() as usize).min(63);
            let p = scale * grid.power[self.strength][row];
            *x = p * (8. * std::f64::consts::LN_10 / PI);
            mag[i] = 1.071575641632
                * 1.0331663f64.powi(((p - 0.0295) * 70.570526123).clamp(0., 2000.) as i32 - 127);
        }
        mag
    }
    fn cosines(spec: &[f64; 65]) -> [f64; 64] {
        let grid = &*GRID;
        // DCT-I followed by DST-I gives the phase at bins 1 through 63.
        std::array::from_fn(|k| {
            (spec[0]
                + if k % 2 == 0 { spec[63] } else { -spec[63] }
                + 2. * (1..63)
                    .map(|i| spec[i] * grid.cos[i * k % 126])
                    .sum::<f64>())
                / 64.
        })
    }
    fn offset(c: &[f64; 64]) -> f64 {
        // Reference phase offset from the odd extension of the cosine
        // coefficients. Compute the auxiliary Fourier component explicitly
        // rather than relying on scratch values outside the DST output.
        let ext = |j: usize| match j {
            0 | 65 => 0.,
            1..=64 => -c[j - 1],
            _ => c[129 - j],
        };
        (0..65)
            .map(|n| {
                let (s, b) = (2. * PI * n as f64 / 65.).sin_cos();
                ext(2 * n) * s + ext(2 * n + 1) * b
            })
            .sum::<f64>()
    }
    fn bins(c: &[f64; 64], mag: &[f64; 65]) -> [(f64, f64); 64] {
        let grid = &*GRID;
        let base = Self::offset(c);
        let phase = |k: usize| {
            c.iter()
                .enumerate()
                .map(|(i, x)| x * grid.sin[(i + 1) * k % 130])
                .sum::<f64>()
                / 32.
        };
        let mut bins = [(0., 0.); 64];
        for k in 0..65 {
            let code = ((if k % 2 == 0 { base } else { -base }) - 2. * phase(k))
                .trunc()
                .clamp(-255., 255.);
            let theta = (code + if code < 0. { -0.5 } else { 0.5 }) * PI / 512.;
            let (s, b) = theta.sin_cos();
            if k == 64 {
                bins[32].0 = mag[k] * b;
            } else {
                bins[k] = (mag[k] * b, mag[k] * s);
            }
        }
        bins
    }
    fn kernel(&self, a: &[f64], fixed: bool) -> [f64; TAPS] {
        let grid = &*GRID;
        let mut spec = Self::spectrum(a);
        let mag = self.magnitude(&mut spec, fixed);
        let c = Self::cosines(&spec);
        let bins = Self::bins(&c, &mag);
        let mut impulse: [f64; TAPS] = std::array::from_fn(|t| {
            bins[0].0
                + 2. * bins
                    .iter()
                    .enumerate()
                    .skip(1)
                    .map(|(k, (x, y))| {
                        let (s, c) = grid.trig[k * t % 128];
                        x * c - y * s
                    })
                    .sum::<f64>()
        });
        if self.tilt {
            impulse[TAPS - 1] = 0.;
            let t = -1.8 * tilt(&impulse[..TAPS - 1]);
            adjust(&mut impulse, t);
        }
        // Direct convolution absorbs the transform pair's factor of 128.
        let norm = 2. / impulse.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-15);
        impulse.map(|x| x * norm)
    }
    fn whiten(&mut self, a: &[f64], samples: &[f64]) {
        // Whiten with the half-frame predictor. Keep unenhanced samples
        // for pitch matching and re-synthesise with a separate delay line.
        debug_assert_eq!(samples.len(), 80);
        let start = super::HISTORY;
        self.white.copy_within(80.., 0);
        for (i, &x) in samples.iter().enumerate() {
            self.white[start + i] = x + a.iter().zip(self.past).map(|(k, h)| k * h).sum::<f64>();
            self.past.rotate_right(1);
            self.past[0] = x;
        }
    }
    fn best_lag(&self, pitch: usize) -> (usize, f64) {
        let start = super::HISTORY;
        if pitch == 0 {
            return (0, 0.);
        }
        let mut lag = 0;
        let mut best = 0.;
        for d in pitch.saturating_sub(3).max(self.min_pitch)..=(pitch + 3).min(self.max_pitch) {
            let dot = self.white[start..]
                .iter()
                .zip(&self.white[start - d..])
                .map(|(x, y)| x * y)
                .sum::<f64>();
            if dot > best {
                best = dot;
                lag = d;
            }
        }
        (lag, best)
    }

    fn pitch_blend(&self, pitch: usize) -> (usize, f64) {
        let start = super::HISTORY;
        let (lag, best) = self.best_lag(pitch);
        if lag == 0 {
            return (0, 0.);
        }
        let e = self.white[start - lag..start - lag + 80]
            .iter()
            .map(|x| x * x)
            .sum::<f64>();
        if e > 0. {
            let ratio = 0.6 * (best / e).min(1.);
            (lag, ratio / (1. + ratio))
        } else {
            (lag, 0.)
        }
    }
    fn synthesize(&mut self, a: &[f64], samples: &mut [f64], pitch: usize) {
        let start = super::HISTORY;
        let (lag, blend) = self.pitch_blend(pitch);
        for (i, x) in samples.iter_mut().enumerate() {
            let value = self.white[start + i];
            *x = value + blend * (self.white[start + i - lag] - value)
                - a.iter().zip(self.synth).map(|(k, h)| k * h).sum::<f64>();
            self.synth.rotate_right(1);
            self.synth[0] = *x;
        }
    }
    fn convolve(&mut self, a: &[f64], block: &[f64], kind: Kind) -> [f64; 128] {
        // Mix in the tail from the previous half even on entry to silence.
        let mut signal = [0.; 128];
        if kind == Kind::Noise {
            signal[..block.len()].copy_from_slice(block);
        } else {
            let h = self.kernel(a, kind == Kind::Fixed);
            for (i, s) in block.iter().enumerate() {
                for (k, x) in h.iter().enumerate() {
                    signal[i + k] += x * s;
                }
            }
        }
        for i in 0..TAPS {
            signal[i] += self.tail[i];
            self.tail[i] = signal[block.len() + i];
        }
        signal
    }
    pub(super) fn apply(&mut self, a: &[f64], block: &mut [f64], kind: Kind, pitch: usize) {
        let orig = block.iter().map(|x| x.abs()).sum::<f64>();
        self.whiten(a, block);
        self.synthesize(a, block, pitch);
        let signal = self.convolve(a, block, kind);
        let energy = signal[..block.len()].iter().map(|x| x.abs()).sum::<f64>();
        let target = if energy > 0. { orig / energy } else { 0. };
        for (x, y) in block.iter_mut().zip(signal) {
            self.gain += 0.01 * (target - self.gain);
            *x = self.gain * y;
            if self.high_pass {
                let z = 0.93980580475 * *x + 1.9330735188 * self.hp[0] - 0.93589198496 * self.hp[1];
                *x = z - 1.99997 * self.hp[0] + self.hp[1];
                self.hp = [z, self.hp[0]];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, Post};
    use crate::wmavoice::HISTORY;

    #[test]
    fn pitch_blend_uses_unmodified_history_and_independent_half_frames() {
        let mut state = Post::new(1, 8000).unwrap();
        // A single candidate delay isolates the blend from the search.
        state.min_pitch = 80;
        state.max_pitch = 80;
        state.white[HISTORY..].fill(1.);
        state.apply(&[0.; 10], &mut [2.; 80], Kind::Adaptive, 80);
        assert_eq!(state.synth[0], 1.625);
        assert_eq!(state.white[HISTORY], 2.);
        state.apply(&[0.; 10], &mut [1.; 80], Kind::Adaptive, 80);
        assert!((state.synth[0] - 1.6 / 1.3).abs() < 1e-12);
        assert_eq!(state.white[HISTORY], 1.);
    }

    #[test]
    fn pitch_search_handles_silence_opposite_polarity_and_extreme_lags() {
        for pitch in [1, HISTORY] {
            let mut state = Post::new(1, 16000).unwrap();
            let mut samples = [0.; 80];
            state.apply(&[0.; 16], &mut samples, Kind::Adaptive, pitch);
            assert_eq!(samples, [0.; 80]);
        }
        let mut state = Post::new(1, 16000).unwrap();
        state.white.fill(-1.);
        state.apply(&[0.; 16], &mut [1.; 80], Kind::Adaptive, 170);
        assert_eq!(state.synth, [1.; 16]);
    }
}
