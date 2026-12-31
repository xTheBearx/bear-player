// How loud the sound is around each frequency, for the equalizer.
use super::spectrum::{BANDS, Pair};
/// Sound that is looked at together, a sixth of a second, and how much of it
/// is new each time.
const SPAN: usize = 8192;
const STEP: usize = 2048;
/// Levels below this, in dB, are silence.
pub const FLOOR: f32 = -60.;
#[derive(Default)]
pub struct Ear {
    pub on: bool,
    /// The last sound, as a ring.
    ring: Vec<Pair>,
    place: usize,
    fresh: usize,
    turns: Vec<Pair>,
    /// How far each band is above the floor, in dB.
    heard: [f32; 31],
}
impl Ear {
    pub fn listen(&mut self, on: bool) {
        if on != self.on {
            *self = Self {
                on,
                ..Self::default()
            }
        }
    }
    /// Level of a third of an octave, where a full sine wave has 0 dB.
    pub fn level(&self, i: usize) -> f32 {
        self.heard[i] + FLOOR
    }
    pub fn quiet(&self) -> bool {
        self.heard == [0.; 31]
    }
    /// Levels rise at once and fall slowly, also when no sound comes any more.
    pub fn fall(&mut self, seconds: f32) {
        for v in &mut self.heard {
            *v = (*v - 45. * seconds).max(0.)
        }
    }
    pub fn hear(&mut self, x: Pair, rate: f32) {
        self.ring.resize(SPAN, [0.; 2]);
        self.ring[self.place] = x;
        self.place = (self.place + 1) % SPAN;
        self.fresh += 1;
        if self.fresh == STEP {
            self.fresh = 0;
            self.measure(rate)
        }
    }
    fn prepare_turns(&mut self) {
        let turn = std::f32::consts::TAU / SPAN as f32;
        if self.turns.is_empty() {
            self.turns = (0..SPAN)
                .map(|i| (turn * i as f32).sin_cos())
                .map(|(s, c)| [c, s])
                .collect();
        }
    }
    fn measure(&mut self, rate: f32) {
        self.prepare_turns();
        // Left and right as one complex signal. They come apart again below,
        // so sound that differs between them does not cancel out.
        let data = (0..SPAN).map(|i| {
            let part = 0.5 - 0.5 * self.turns[i][0];
            self.ring[(self.place + i) % SPAN].map(|v| v * part)
        });
        let mut data = data.collect::<Vec<_>>();
        transform(&mut data, &self.turns);
        let square = |v: Pair| v[0] * v[0] + v[1] * v[1];
        let scale = 8. / (3. * (SPAN * SPAN) as f32);
        let power = |k: usize| scale * (square(data[k]) + square(data[SPAN - k]));
        for (v, &hz) in self.heard.iter_mut().zip(&BANDS) {
            // From one edge of the band to the other, with parts of a bin.
            let edge = |sixths: f32| hz * 2f32.powf(sixths / 6.) * SPAN as f32 / rate + 0.5;
            let (a, b) = (edge(-1.), edge(1.).min(SPAN as f32 / 2.));
            let sum = (a as usize..=b as usize).map(|k| {
                let part = b.min(k as f32 + 1.) - a.max(k as f32);
                power(k.max(1)) * part.max(0.)
            });
            let level = 10. * sum.sum::<f32>().max(1e-9).log10();
            *v = v.max((level - FLOOR).min(-FLOOR))
        }
    }
}
/// Fourier transform in place, for a power of two.
fn transform(data: &mut [Pair], turns: &[Pair]) {
    let n = data.len();
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if i < j {
            data.swap(i, j)
        }
    }
    let mut half = 1;
    while half < n {
        for block in data.chunks_exact_mut(2 * half) {
            let (low, high) = block.split_at_mut(half);
            for (i, (a, b)) in low.iter_mut().zip(high).enumerate() {
                let [c, s] = turns[i * (n / (2 * half))];
                let t = [b[0] * c + b[1] * s, b[1] * c - b[0] * s];
                *b = [a[0] - t[0], a[1] - t[1]];
                *a = [a[0] + t[0], a[1] + t[1]];
            }
        }
        half *= 2
    }
}
#[cfg(test)]
fn waves(ear: &mut Ear, hz: f32, gain: Pair, rate: f32) {
    for i in 0..3 * SPAN {
        if i == 2 * SPAN {
            // The start of a tone is a click, which is everywhere.
            ear.fall(9.)
        }
        let v = (std::f32::consts::TAU * (hz * i as f32 / rate).fract()).sin();
        ear.hear(gain.map(|g| g * v), rate)
    }
}
#[test]
fn levels_of_tones() {
    for rate in [44100., 48000.] {
        for i in [8, 17, 24, 30] {
            // Also off the middle of a band, and in one ear or against the other.
            for (shift, gain, want) in [
                (1., [1., 1.], 0.),
                (1.07, [0.1, 0.1], -20.),
                (0.95, [0.1, -0.1], -20.),
                (1., [0.1, 0.], -23.),
            ] {
                check_tone(rate, i, shift, (gain, want));
            }
        }
    }
}

#[cfg(test)]
fn check_tone(rate: f32, i: usize, shift: f32, (gain, want): (Pair, f32)) {
    let mut ear = Ear::default();
    ear.listen(true);
    waves(&mut ear, BANDS[i] * shift, gain, rate);
    let near = (ear.level(i) - want).abs();
    assert!(near < 0.6, "{rate} {i} {shift} {}", ear.level(i));
    for j in (0..31).filter(|j| i.abs_diff(*j) > 3) {
        assert!(ear.level(j) < want - 30., "{i} {j} {}", ear.level(j))
    }
    ear.fall(0.1);
    assert!((ear.level(i) - want + 4.5).abs() < 0.6);
    ear.fall(2.);
    assert!(ear.quiet());
}
