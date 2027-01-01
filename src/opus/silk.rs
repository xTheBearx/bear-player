//! SILK channel state, subframe prediction and stereo reconstruction.
use super::{Decoder, Range, tables};
use parameters::lpc;
use tables::*;

mod parameters;

const HISTORY: usize = 320;
type Stereo = [f64; 2];
type Audio = Vec<Stereo>;
type Activity = [[bool; 3]; Mode::CHANNELS];

#[derive(Default, Clone)]
pub(super) struct Silk {
    history: Vec<f64>,
    prev: Vec<i32>,
    log: i32,
    pitch: i32,
}

#[derive(Clone, Copy)]
struct Mode {
    bw: usize,
    count: usize,
    short: bool,
    stereo: bool,
}

impl Mode {
    const CHANNELS: usize = 2;
    fn new(toc: u8) -> Self {
        let config = if toc >= 96 {
            8 + ((toc >> 3) & 1) as usize
        } else {
            (toc >> 3) as usize
        };
        Self {
            bw: config / 4,
            stereo: toc & 4 != 0,
            count: [1, 1, 2, 3][config % 4],
            short: config % 4 == 0,
        }
    }

    fn khz(self) -> usize {
        8 + 4 * self.bw
    }

    fn subframes(self) -> usize {
        if self.short { 2 } else { 4 }
    }

    fn activity(self, r: &mut Range) -> (Activity, [usize; Mode::CHANNELS]) {
        let mut active = [[false; 3]; Mode::CHANNELS];
        let mut recovery = [0; Mode::CHANNELS];
        for c in 0..=self.stereo as usize {
            for a in &mut active[c][..self.count] {
                *a = r.bit()
            }
            recovery[c] = r.bit() as usize;
        }
        for mask in &mut recovery {
            if *mask != 0 && self.count > 1 {
                *mask = r.read(if self.count == 2 {
                    &[0, 53, 53, 150]
                } else {
                    &[0, 41, 20, 29, 41, 15, 28, 82]
                });
            }
        }
        (active, recovery)
    }
}

struct Channel {
    mode: Mode,
    active: bool,
    first: bool,
    scale_coded: bool,
}

impl Channel {
    fn new(mode: Mode, active: bool, first: bool) -> Self {
        Self {
            mode,
            active,
            first,
            scale_coded: first,
        }
    }
}

struct Filters {
    early: Vec<f64>,
    late: Vec<f64>,
    interpolated: bool,
}

struct Pitch {
    lag: Vec<usize>,
    taps: Vec<&'static [i32]>,
    scale: f64,
}

impl Silk {
    fn frame(&mut self, r: &mut Range, channel: Channel) -> Option<Vec<f64>> {
        let mode = channel.mode;
        let kind = if channel.active {
            2 + r.read(&[24, 74, 148, 10])
        } else {
            r.read(&[26, 230])
        };
        let voiced = kind >= 4;
        let count = mode.subframes();
        let gains = self.gains(r, kind, &channel);
        let filters = self.filters(r, mode, voiced);
        let pitch = if voiced {
            Some(self.pitch(r, mode, channel))
        } else {
            self.pitch = 0;
            None
        };
        let size = 5 * mode.khz();
        let len = count * size;
        let excitation = r.excitation(kind, len);
        let mut synth = Synthesis::new(&mut self.history, filters, pitch, len);
        for (s, &gain) in gains.iter().enumerate() {
            let samples = &excitation[s * size..(s + 1) * size];
            synth.subframe(s, gain, samples)?;
        }
        Some(synth.finish(&mut self.history))
    }

    fn gains(&mut self, r: &mut Range, kind: usize, ch: &Channel) -> Vec<f64> {
        let mut gains = vec![];
        for i in 0..ch.mode.subframes() {
            if ch.first && i == 0 {
                let g = 8 * r.read(GAIN[kind / 2]) + r.read(&[32; 8]);
                self.log = (g as i32).max(self.log - 16)
            } else {
                let delta = r.read(DELTA[0]) as i32;
                let gain = (self.log + delta - 4).max(2 * delta - 16);
                self.log = gain.clamp(0, 63);
            }
            let log = ((0x1D1C71 * self.log) >> 16) + 2090;
            let f = log & 127;
            let base = 1i64 << (log >> 7);
            let offset = (((-174 * f * (128 - f)) >> 16) + f) as i64;
            gains.push((base + offset * (base >> 7)) as f64 / 65536.);
        }
        gains
    }

    fn filters(&mut self, r: &mut Range, mode: Mode, voiced: bool) -> Filters {
        let wb = usize::from(mode.bw == 2);
        let lsf = r.lsf(wb, voiced);
        let mut w = if mode.short {
            4
        } else {
            r.read(INTERP[0]) as i32
        };
        if self.prev.len() != lsf.len() {
            w = 4
        }
        let late = lpc(&lsf);
        let early = if w == 4 {
            late.clone()
        } else {
            lpc(&self
                .prev
                .iter()
                .zip(&lsf)
                .map(|(&a, &b)| a + ((w * (b - a)) >> 2))
                .collect::<Vec<_>>())
        };
        self.prev = lsf;
        Filters {
            early,
            late,
            interpolated: w < 4,
        }
    }

    fn pitch(&mut self, r: &mut Range, mode: Mode, channel: Channel) -> Pitch {
        let khz = mode.khz();
        let delta = if !channel.first && self.pitch != 0 {
            r.read(CHANGE[0])
        } else {
            0
        };
        self.pitch = if delta != 0 {
            self.pitch + delta as i32 - 9
        } else {
            (khz * 2 + khz / 2 * r.read(HIGH[0]) + r.read(LOW[mode.bw])) as i32
        };
        let idx = 2 * usize::from(mode.bw != 0) + usize::from(!mode.short);
        let mut lag = vec![];
        for &off in LAG[[0, 3, 14, 26][idx] + r.read(CONTOUR[idx])] {
            let rate = khz as i32;
            let value = (self.pitch + off).clamp(2 * rate, 18 * rate);
            lag.push(value as usize);
        }
        let period = r.read(PERIOD[0]);
        let mut taps = vec![];
        for _ in 0..mode.subframes() {
            taps.push(TAPS[[0, 8, 24][period] + r.read(FILTER[period])]);
        }
        let mut scale = 15565. / 16384.;
        if channel.scale_coded {
            scale = [15565., 12288., 8192.][r.read(&[128, 64, 64])] / 16384.;
        }
        Pitch { lag, taps, scale }
    }
}

struct Synthesis {
    samples: Vec<f64>,
    residual: Vec<f64>,
    filters: Filters,
    pitch: Option<Pitch>,
}

fn predict(samples: &[f64], a: &[f64], j: usize) -> f64 {
    a.iter()
        .enumerate()
        .map(|(k, t)| t * samples[j - k - 1])
        .sum()
}

impl Synthesis {
    fn new(
        history: &mut Vec<f64>,
        filters: Filters,
        pitch: Option<Pitch>,
        frame_length: usize,
    ) -> Self {
        let mut samples = std::mem::take(history);
        samples.resize(HISTORY, 0.);
        let mut residual = Vec::with_capacity(HISTORY + frame_length);
        residual.resize(HISTORY, 0.);
        Self {
            samples,
            filters,
            pitch,
            residual,
        }
    }

    fn prepare(&mut self, s: usize, size: usize) {
        let Some(pitch) = &self.pitch else {
            return;
        };
        let start = self.samples.len();
        let a = if s < 2 {
            &self.filters.early
        } else {
            &self.filters.late
        };
        let boundary = if s >= 2 && self.filters.interpolated {
            HISTORY + 2 * size
        } else {
            HISTORY
        };
        let scale = if boundary == HISTORY { pitch.scale } else { 1. };
        for j in start - pitch.lag[s] - 2..start.min(boundary) {
            let sample = self.samples[j] - predict(&self.samples, a, j);
            self.residual[j] = sample.clamp(-1., 1.) * scale;
        }
    }

    fn subframe(&mut self, s: usize, gain: f64, samples: &[f64]) -> Option<()> {
        self.prepare(s, samples.len());
        let a = if s < 2 {
            &self.filters.early
        } else {
            &self.filters.late
        };
        for &input in samples {
            let j = self.samples.len();
            let mut v = input * gain;
            if let Some(pitch) = &self.pitch {
                for k in 0..5 {
                    let old = self.residual[j - pitch.lag[s] + 2 - k];
                    v += old * pitch.taps[s][k] as f64 / 128.;
                }
            }
            self.residual.push(v);
            let out = v + predict(&self.samples, a, j);
            if !out.is_finite() || out.abs() > 16. {
                return None;
            }
            self.samples.push(out);
        }
        Some(())
    }

    fn finish(mut self, history: &mut Vec<f64>) -> Vec<f64> {
        *history = self.samples[self.samples.len() - HISTORY..].to_vec();
        self.samples.split_off(HISTORY)
    }
}

fn consume_weights(r: &mut Range, side: bool) {
    weights(r);
    if !side {
        r.read(&[192, 64]);
    }
}

fn weights(r: &mut Range) -> [f64; 2] {
    let table = [
        -13732, -10050, -8266, -7526, -6500, -5000, -2950, -820, // negative
        820, 2950, 5000, 6500, 7526, 8266, 10050, 13732, // positive
    ];
    let n = r.read(&[
        7, 2, 1, 1, 1, 10, 24, 8, 1, 1, // lower groups
        3, 23, 92, 23, 3, // central group
        1, 1, 8, 24, 10, 1, 1, 1, 2, 7, // upper groups
    ]);
    let mut weight = |group: usize| {
        let i: usize = 3usize * group + r.read(&[85, 86, 85]);
        let f = 2 * r.read(&[51, 51, 52, 51, 51]) as i32 + 1;
        let step = ((table[i + 1] - table[i]) * 6554) >> 16;
        (table[i] + step * f) as f64 / 8192.
    };
    let a = weight(n / 5);
    let b = weight(n % 5);
    [a - b, b]
}

impl Decoder {
    pub(super) fn decode(&mut self, toc: u8, r: &mut Range) -> Option<Audio> {
        let mode = Mode::new(toc);
        let (active, recovery) = mode.activity(r);
        self.redundant(r, mode, recovery)?;
        let mut out = vec![];
        for i in 0..mode.count {
            let next = if mode.stereo { weights(r) } else { [0.; 2] };
            let side_active = active[1][i];
            let coded = mode.stereo && (side_active || r.read(&[192, 64]) == 0);
            let main = Channel::new(mode, active[0][i], i == 0);
            let mid = self.silk.frame(r, main)?;
            let side = if coded {
                let mut channel = Channel::new(mode, side_active, i == 0);
                channel.first |= self.side.prev.is_empty();
                self.side.frame(r, channel)?
            } else {
                self.side = Silk::default();
                vec![0.; mid.len()]
            };
            self.stereo((&mid, &side), mode, next, &mut out);
        }
        Some(out)
    }

    // Redundant frames refer to earlier playback. Consume their symbols
    // without modifying either regular prediction history.
    fn redundant(
        &mut self,
        r: &mut Range,
        mode: Mode,
        recovery: [usize; Mode::CHANNELS],
    ) -> Option<()> {
        for i in 0..mode.count {
            let side = recovery[1] >> i & 1 != 0;
            for (c, &mask) in recovery.iter().enumerate() {
                if mask >> i & 1 == 0 {
                    continue;
                }
                if mode.stereo && c == 0 {
                    consume_weights(r, side);
                }
                let independent = i == 0 || mask >> (i - 1) & 1 == 0;
                let channel = Channel::new(mode, true, independent);
                self.fec[c].frame(r, channel)?;
            }
        }
        Some(())
    }

    fn stereo(
        &mut self,
        (mid, side): (&[f64], &[f64]),
        mode: Mode,
        next: Stereo,
        output: &mut Audio,
    ) {
        for (j, (&m, &s)) in mid.iter().zip(side).enumerate() {
            let m = m.clamp(-1., 1.);
            let t = ((j + 1) as f64 / (mode.khz() * 8) as f64).min(1.);
            let w = |k: usize| self.weights[k] * (1. - t) + next[k] * t;
            let diff = self.last[2]
                + w(1) * self.last[1]
                + w(0) * (self.last[0] + 2. * self.last[1] + m) * 0.25;
            output.push([self.last[1] + diff, self.last[1] - diff]);
            self.last = [self.last[1], m, s.clamp(-1., 1.)];
        }
        self.weights = next;
    }
}

#[test]
fn synthesis_rejects_unstable_output_and_retains_the_exact_tail() {
    let filters = || Filters {
        early: vec![0.5],
        late: vec![0.25],
        interpolated: true,
    };
    let mut prior = vec![1.; HISTORY];
    let mut frame = Synthesis::new(&mut prior, filters(), None, 3);
    frame.subframe(0, 2., &[0.25, 0.]).unwrap();
    frame.subframe(2, 2., &[0.]).unwrap();
    assert_eq!(frame.finish(&mut prior), [1., 0.5, 0.125]);
    assert_eq!(prior.len(), HISTORY);
    assert_eq!(prior[HISTORY - 2..], [0.5, 0.125]);
    let mut next = Synthesis::new(&mut prior, filters(), None, 3);
    assert!(next.subframe(0, 1., &[16.]).is_none());
}

#[test]
fn interpolated_pitch_rebuilds_only_the_residual_before_the_boundary() {
    let filters = Filters {
        early: vec![0.],
        late: vec![0.5],
        interpolated: true,
    };
    const ZERO: &[i32] = &[0; 5];
    let pitch = Pitch {
        lag: vec![4; 4],
        taps: vec![ZERO; 4],
        scale: 0.5,
    };
    let mut prior = vec![1.; HISTORY];
    let mut frame = Synthesis::new(&mut prior, filters, Some(pitch), 6);
    frame.subframe(0, 1., &[1., 1.]).unwrap();
    frame.subframe(1, 1., &[1., 1.]).unwrap();
    assert_eq!(frame.residual[HISTORY - 1], 0.5);
    frame.subframe(2, 1., &[0., 0.]).unwrap();
    assert_eq!(frame.residual[HISTORY + 3], 0.5);
    assert_eq!(frame.residual[HISTORY + 4], 0.);
}
