//! Layer III antialiasing, windowed transforms and the shared MPEG synthesis bank.
use super::{Info, PI};
use crate::coeff::SYNTH;
use std::sync::LazyLock;
pub(crate) struct Bank {
    over: [f64; 576],
    history: [f64; 1024],
}
impl Default for Bank {
    fn default() -> Self {
        Self {
            over: [0.; 576],
            history: [0.; 1024],
        }
    }
}
static MATRIX: LazyLock<[[f64; 32]; 64]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        std::array::from_fn(|k| ((16 + i) as f64 * (2 * k + 1) as f64 * PI / 64.).cos())
    })
});
// Windowed inverse transforms: one row per output sample for the normal,
// start and stop shapes, then the short window.
type Long = [[f64; 18]; 36];
static HYBRID: LazyLock<[Long; 3]> = LazyLock::new(|| {
    std::array::from_fn(|mode| {
        std::array::from_fn(|i| {
            let j = if mode == 2 { 35 - i } else { i };
            let w = match (mode, j) {
                (1 | 2, 18..=23) => 1.,
                (1 | 2, 24..=29) => (PI / 12. * (j as f64 - 17.5)).sin(),
                (1 | 2, 30..) => 0.,
                _ => (PI / 36. * (i as f64 + 0.5)).sin(),
            };
            std::array::from_fn(|k| w * cosine(36, i, k))
        })
    })
});
static BRIEF: LazyLock<[[f64; 6]; 12]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let w = (PI / 12. * (i as f64 + 0.5)).sin();
        std::array::from_fn(|k| w * cosine(12, i, k))
    })
});
fn cosine(n: usize, i: usize, k: usize) -> f64 {
    (PI / n as f64 * (i as f64 + 0.5 + n as f64 / 4.) * (2 * k + 1) as f64).cos()
}
impl Bank {
    fn alias(x: &mut [f64; 576], g: Info) {
        for block in 1..if g.kind != 2 {
            32
        } else if g.mixed {
            2
        } else {
            1
        } {
            for (j, c) in [
                -0.6f64, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037,
            ]
            .into_iter()
            .enumerate()
            {
                let i = block * 18 - 1 - j;
                let k = block * 18 + j;
                let s = (1. + c * c).sqrt();
                (x[i], x[k]) = ((x[i] - x[k] * c) / s, (x[k] + x[i] * c) / s)
            }
        }
    }
    fn hybrid(line: &[f64], mode: usize) -> [f64; 36] {
        let mut u = [0.; 36];
        if line.iter().all(|&v| v == 0.) {
            // Silent subbands only continue the previous overlap.
        } else if mode == 2 {
            for w in 0..3 {
                for (i, row) in BRIEF.iter().enumerate() {
                    u[6 + 6 * w + i] += (0..6).map(|k| line[3 * k + w] * row[k]).sum::<f64>();
                }
            }
        } else {
            for (u, row) in u.iter_mut().zip(&HYBRID[[0, 1, 0, 2][mode]]) {
                *u = line.iter().zip(row).map(|(a, b)| a * b).sum()
            }
        }
        u
    }
    pub(super) fn render(&mut self, mut x: [f64; 576], g: Info) -> [f32; 576] {
        Self::alias(&mut x, g);
        let mut samples = [0.; 576];
        for block in 0..32 {
            let p = block * 18;
            let mode = if g.mixed && block < 2 { 0 } else { g.kind };
            let line = &x[p..p + 18];
            let u = Self::hybrid(line, mode);
            for i in 0..18 {
                x[p + i] = (u[i] + self.over[p + i]) * if i & block & 1 != 0 { -1. } else { 1. };
                self.over[p + i] = u[i + 18]
            }
        }
        for i in 0..18 {
            let band = std::array::from_fn(|k| x[k * 18 + i]);
            samples[i * 32..i * 32 + 32].copy_from_slice(&self.synthesize(band));
        }
        samples
    }
    pub(crate) fn synthesize(&mut self, x: [f64; 32]) -> [f32; 32] {
        let mut samples = [0.; 32];
        self.history.copy_within(0..960, 64);
        // Subbands above the encoder's lowpass are silent.
        let used = x.iter().rposition(|&v| v != 0.).map_or(0, |i| i + 1);
        for (h, row) in self.history.iter_mut().zip(&*MATRIX) {
            *h = row[..used].iter().zip(&x).map(|(a, b)| a * b).sum()
        }
        for j in 0..32 {
            let v: f64 = (0..16)
                .map(|k| self.history[k * 64 + (k % 2) * 32 + j] * SYNTH[k * 32 + j] as f64)
                .sum();
            samples[j] = (v / 65536.) as f32
        }
        samples
    }
}
