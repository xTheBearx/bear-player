//! Predict and overlap AAC spectra to produce one channel of PCM.

use super::*;

/// Backward adaptive predictor of one Main profile coefficient, computed with
/// 16-bit floating point state (ISO/IEC 13818-7, 13.3).
#[derive(Clone)]
struct Predictor {
    r: [f32; 2],
    cor: [f32; 2],
    var: [f32; 2],
}
impl Default for Predictor {
    fn default() -> Self {
        Self {
            r: [0.; 2],
            cor: [0.; 2],
            var: [1.; 2],
        }
    }
}
impl Predictor {
    fn run(&mut self, x: &mut f64, used: bool) {
        let cut = |v: f32| f32::from_bits(v.to_bits() & 0xffff0000);
        let near = |v: f32| f32::from_bits(v.to_bits().wrapping_add(0x8000) & 0xffff0000);
        let even = |v: f32| {
            let b = v.to_bits();
            f32::from_bits(b.wrapping_add(0x7fff + (b >> 16 & 1)) & 0xffff0000)
        };
        const A: f32 = 0.953125;
        const DECAY: f32 = 0.90625;
        let k: [f32; 2] = std::array::from_fn(|i| {
            if self.var[i] > 1. {
                self.cor[i] * even(A / self.var[i])
            } else {
                0.
            }
        });
        let [r0, r1] = self.r;
        if used {
            *x += near(k[0] * r0 + k[1] * r1) as f64
        }
        let e0 = *x as f32;
        let e1 = e0 - k[0] * r0;
        self.cor[1] = cut(DECAY * self.cor[1] + r1 * e1);
        self.var[1] = cut(DECAY * self.var[1] + 0.5 * (r1 * r1 + e1 * e1));
        self.cor[0] = cut(DECAY * self.cor[0] + r0 * e0);
        self.var[0] = cut(DECAY * self.var[0] + 0.5 * (r0 * r0 + e0 * e0));
        self.r = [cut(A * e0), cut(A * (r0 - k[0] * e0))];
    }
}
/// The standard windows are used in every frame.
static WINDOWS: LazyLock<Vec<Vec<f64>>> = LazyLock::new(|| {
    [1024, 128, 960, 120]
        .into_iter()
        .flat_map(|n| [window(n, false), window(n, true)])
        .collect()
});
fn shape(frame: usize, short: bool, kbd: bool) -> &'static [f64] {
    &WINDOWS[usize::from(kbd) + if short { 2 } else { 0 } + if frame == 960 { 4 } else { 0 }]
}
pub(crate) fn window(n: usize, kbd: bool) -> Vec<f64> {
    if !kbd {
        return (0..n)
            .map(|i| (PI * (i as f64 + 0.5) / (2 * n) as f64).sin())
            .collect();
    }
    let mut sum = 0.;
    let mut result = vec![];
    for i in 0..=n {
        let z = 2. * i as f64 / n as f64 - 1.;
        let alpha = match n {
            128 | 120 => 6.,
            256 => 5.,
            _ => 4.,
        };
        let a = (PI * alpha).powi(2) * (1. - z * z) / 4.;
        let (mut v, mut term) = (1., 1.);
        for k in 1..40 {
            term *= a / (k * k) as f64;
            v += term
        }
        sum += v;
        if i < n {
            result.push(sum)
        }
    }
    result.iter_mut().for_each(|v| *v = (*v / sum).sqrt());
    result
}
/// Filter bank and prediction state of one channel.
#[derive(Default)]
pub(super) struct State {
    last: Vec<f64>,
    shape: bool,
    predictors: Vec<Predictor>,
    /// Two frames of output for long term prediction.
    output: Vec<f64>,
}
impl State {
    pub(super) fn predict(&mut self, ch: &mut Channel, c: Context) {
        if c.object != 1 {
            return;
        }
        let w = &ch.w;
        if w.seq == 2 || self.predictors.is_empty() {
            self.predictors = vec![Default::default(); 672];
        }
        if w.seq == 2 {
            return;
        }
        for sfb in 0..PREDICTED[c.idx].min(w.edges.len() - 1) {
            let used = w
                .predict
                .as_ref()
                .is_some_and(|p| p.get(sfb) == Some(&true));
            let start = w.edges[sfb];
            let samples = &mut ch.x[start..w.edges[sfb + 1]];
            let predictors = self.predictors.iter_mut().skip(start);
            for (predictor, sample) in predictors.zip(samples) {
                predictor.run(sample, used)
            }
        }
        if w.reset != 0 {
            for p in self.predictors.iter_mut().skip(w.reset - 1).step_by(30) {
                *p = Default::default()
            }
        }
    }
    // Predict the spectrum from earlier output, which overlaps this frame.
    pub(super) fn long_term(&self, ch: &mut Channel, frame: usize) {
        let (Some(ltp), false) = (&ch.w.ltp, ch.w.seq == 2) else {
            return;
        };
        if self.output.len() != 2 * frame || self.last.len() != frame {
            return;
        }
        let known = 2 * frame - ltp.lag.min(2 * frame);
        let mut y: Vec<_> = self.output[known..]
            .iter()
            .chain(&self.last)
            .take(2 * frame)
            .map(|v| v * ltp.gain)
            .collect();
        y.resize(2 * frame, 0.);
        self.window(&mut y, &ch.w, frame);
        let mut x = [0.; 1024];
        x[..frame].copy_from_slice(&crate::mdct::forward(&y));
        ch.filter(&mut x, true);
        for (sfb, _) in ltp.used.iter().enumerate().filter(|v| *v.1) {
            for k in ch.w.edges[sfb]..ch.w.edges[sfb + 1] {
                ch.x[k] += x[k]
            }
        }
    }
    // Slopes of a long, start or stop window.
    fn window(&self, y: &mut [f64], w: &Windows, frame: usize) {
        for side in 0..2 {
            let short = w.seq == if side == 0 { 3 } else { 1 };
            let win = shape(frame, short, if side == 0 { self.shape } else { w.kbd });
            let flat = (frame - win.len()) / 2;
            for i in 0..frame {
                let j = if side == 0 { i } else { 2 * frame - 1 - i };
                y[j] *= if i < flat {
                    0.
                } else {
                    win.get(i - flat).copied().unwrap_or(1.)
                }
            }
        }
    }
    fn transform(&self, ch: &Channel, n: usize) -> Vec<f64> {
        let mut y = vec![0.; 2 * n];
        if ch.w.seq == 2 {
            let step = n / 8;
            for i in 0..8 {
                let v = crate::mdct::inverse(&ch.x[i * step..(i + 1) * step]);
                let a = shape(n, true, if i == 0 { self.shape } else { ch.w.kbd });
                let b = shape(n, true, ch.w.kbd);
                let at = (n - step) / 2 + i * step;
                for j in 0..step {
                    y[at + j] += v[j] * a[j];
                    y[at + step + j] += v[step + j] * b[step - 1 - j]
                }
            }
        } else {
            y = crate::mdct::inverse(&ch.x[..n]);
            self.window(&mut y, &ch.w, n);
        }

        y
    }
    pub(super) fn render(&mut self, ch: &Channel, c: Context) -> Vec<f32> {
        let n = c.frame;

        let mut y = self.transform(ch, n);
        self.shape = ch.w.kbd;
        self.last.resize(n, 0.);
        for (v, old) in y.iter_mut().zip(&self.last) {
            *v += old
        }
        self.last.copy_from_slice(&y[n..]);
        y.truncate(n);
        let samples = y.iter().map(|v| (v / 32768.) as f32).collect();
        if c.object == 4 {
            self.output.resize(2 * n, 0.);
            self.output.drain(..n);
            self.output.extend(y);
        }
        samples
    }
}
