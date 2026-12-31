// RFC 6716 sections 4.1, 4.3. Allocations are measured in eighths of a bit.
use super::{Range, model::*};

mod allocation;
mod shape;
mod spectrum;
mod stereo;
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
            x = (x * x) >> 15;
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
        let mut size = (((32768 - 32 - zero) * (16384 - decay)) >> 15) + 1;
        let mut v = 1;
        while size > 1 && x >= lo + 2 * size {
            lo += 2 * size;
            size = (((size - 1) * decay) >> 14) + 1;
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
    /// Energies of the last two frames, for the anti-collapse floor.
    old: [[[f64; 21]; 2]; 2],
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
fn norm(x: &mut [f64], gain: f64) {
    let a = gain / x.iter().map(|v| v * v).sum::<f64>().max(1e-20).sqrt();
    for v in x {
        *v *= a
    }
}
/// A shape's fractional bit budget, time resolution and folding source.
/// Each recursive branch receives its own copy, sharing only decoder state.
#[derive(Clone, Copy)]
struct Plan<'a> {
    bits: i32,
    lm: i32,
    blocks: usize,
    tf: i32,
    log: i32,
    low: &'a [f64],
    fill: u32,
}
struct Shape<'a, 'b> {
    r: &'a mut Range<'b>,
    spread: usize,
    remaining: i32,
    seed: &'a mut u32,
}
pub(super) fn window(i: usize) -> f64 {
    let half = std::f64::consts::FRAC_PI_2;
    (half * (half * (i as f64 + 0.5) / 120.).sin().powi(2)).sin()
}
fn transform(freq: &[f64], blocks: usize, overlap: &mut Vec<f64>) -> Vec<f64> {
    let n = freq.len() / blocks;
    let mut out = vec![];
    overlap.resize(120, 0.);
    for b in 0..blocks {
        let x: Vec<_> = freq
            .iter()
            .skip(b)
            .step_by(blocks)
            .map(|v| v * n as f64)
            .collect();
        // The window has flat parts around a fixed overlap.
        let y = crate::mdct::inverse(&x);
        for (i, &value) in y[n / 2 - 60..][..n + 120].iter().enumerate() {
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
        let mut layout = Self::layout(toc);
        let mut pitch = Pitch::default();
        let spectra = self.read_spectrum(&mut r, &mut layout, hybrid, &mut pitch);
        self.update_energy(&layout);
        self.seed = r.range;
        self.synthesize(&layout, spectra, pitch)
    }
    fn layout(toc: u8) -> Layout {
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

        Layout::new(start, end, lm, ch)
    }
    fn read_spectrum(
        &mut self,
        r: &mut Range,
        layout: &mut Layout,
        hybrid: bool,
        pitch: &mut Pitch,
    ) -> [Vec<f64>; 2] {
        let (lm, ch) = (layout.lm, layout.ch);
        let budget = r.data.len() as i32 * 8;
        let silence = r.tell() >= budget || (!hybrid && r.flag(15));
        if silence {
            self.energy = [[-28.; 21]; 2];
            [vec![0.; 120 << lm], vec![0.; 120 << lm]]
        } else {
            if !hybrid && r.tell() + 16 <= budget && r.flag(1) {
                *pitch = Self::pitch_data(r, budget);
            }
            if ch == 1 {
                for i in 0..21 {
                    self.energy[0][i] = self.energy[0][i].max(self.energy[1][i])
                }
            }
            layout.energies(r, &mut self.energy);
            layout.allocate(r);
            let x = layout.spectrum(r, self);
            if ch == 1 {
                self.energy[1] = self.energy[0]
            }
            x
        }
    }
    fn pitch_data(r: &mut Range, budget: i32) -> Pitch {
        let octave = r.uint(6) as usize;
        let period = (16 << octave) + r.raw(4 + octave) as usize - 1;
        let gain = 3. * (1. + r.raw(3) as f64) / 32.;
        let tap = if r.tell() + 2 <= budget {
            r.pdf(&[2, 1, 1])
        } else {
            0
        };
        Pitch { period, gain, tap }
    }
    fn update_energy(&mut self, layout: &Layout) {
        let (start, end) = (layout.start, layout.end);
        for c in 0..2 {
            for i in 0..21 {
                let e = self.energy[c][i];
                if !(start..end).contains(&i) {
                    self.energy[c][i] = 0.;
                    self.old[0][c][i] = -28.;
                    self.old[1][c][i] = -28.;
                } else if layout.transient {
                    self.old[0][c][i] = self.old[0][c][i].min(e)
                } else {
                    self.old[1][c][i] = self.old[0][c][i];
                    self.old[0][c][i] = e
                }
            }
        }
    }
    fn synthesize(
        &mut self,
        layout: &Layout,
        spectra: [Vec<f64>; 2],
        pitch: Pitch,
    ) -> Option<Vec<[f64; 2]>> {
        let (lm, ch) = (layout.lm, layout.ch);
        let mut out = vec![[0.; 2]; 120 << lm];
        // A mono frame continues both channels of an earlier stereo frame.
        for c in 0..2 {
            let samples = transform(
                &spectra[c.min(ch - 1)],
                if layout.transient { 1 << lm } else { 1 },
                &mut self.overlap[c],
            );

            self.filter_output(c, pitch, samples, &mut out)?;
        }
        self.pitch = [if lm == 0 { self.pitch[1] } else { pitch }, pitch];
        Some(out)
    }

    fn filter_output(
        &mut self,
        c: usize,
        pitch: Pitch,
        samples: Vec<f64>,
        out: &mut [[f64; 2]],
    ) -> Option<()> {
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

        Some(())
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

#[cfg(test)]
mod tests;
