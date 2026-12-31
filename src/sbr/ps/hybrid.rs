//! Hybrid filter bank for the low QMF bands.
use super::{Complex, PI, Slot, Stereo, mul, scale, sub};
use crate::sbr::norm;
type Bins = Vec<(usize, Complex)>;
impl Stereo {
    pub(super) fn hybrid(&self, t: usize, slot: &Slot, map: &[usize]) -> (Bins, [f64; 34]) {
        let mut hybrid = Vec::with_capacity(map.len());
        let mut power = [0.; 34];
        for (k, &direct) in slot.iter().enumerate() {
            let bands = if self.wide {
                [12, 8, 4, 4, 4].get(k).copied()
            } else {
                [8, 2, 2].get(k).copied()
            }
            .unwrap_or(1);
            let subbands = self.split(t, k, bands, direct);
            let n = if !self.wide && k == 0 { 6 } else { bands };
            for &direct in &subbands[..n] {
                power[map[hybrid.len()]] += norm(direct);
                hybrid.push((k, direct));
            }
        }
        (hybrid, power)
    }
    fn split(&self, t: usize, k: usize, bands: usize, direct: Complex) -> [Complex; 12] {
        let mut subbands = [[0.; 2]; 12];
        if bands == 1 {
            subbands[0] = direct;
            return subbands;
        }
        let taps = self.taps(bands);
        for (i, band) in subbands.iter_mut().enumerate().take(bands) {
            for j in 0..13usize {
                let phase = if bands == 2 {
                    PI * i as f64
                } else {
                    PI * (2 * i + 1) as f64 / bands as f64
                } * (6. - j as f64);
                let sample = scale(
                    mul(self.history[t + j][k], [phase.cos(), phase.sin()]),
                    taps[j.min(12 - j)],
                );
                *band = sub(*band, scale(sample, -1.));
            }
        }
        if !self.wide && k == 0 {
            let v = subbands;
            subbands[..6].copy_from_slice(&[
                v[6],
                v[7],
                v[0],
                v[1],
                sub(v[2], scale(v[5], -1.)),
                sub(v[3], scale(v[4], -1.)),
            ])
        } else if bands == 2 && k == 1 {
            subbands.swap(0, 1)
        }
        subbands
    }
    fn taps(&self, bands: usize) -> [f64; 7] {
        match bands {
            2 => [
                0.,
                0.01899487526,
                0.,
                -0.072931391675,
                0.,
                0.30596630545,
                0.5,
            ],
            4 => [
                -0.05908211156,
                -0.04871498375,
                0.,
                0.07778723916,
                0.16486303567,
                0.23279856663,
                0.25,
            ],
            8 if self.wide => [
                0.015656756,
                0.037527164,
                0.054178914,
                0.084170441,
                0.103073442,
                0.122224522,
                0.125,
            ],
            8 => [
                0.0074608295,
                0.0227042095,
                0.0454686593,
                0.0726611393,
                0.0988510858,
                0.117937106,
                0.125,
            ],
            _ => [
                0.040811799,
                0.038128110,
                0.051449081,
                0.063998312,
                0.074283138,
                0.081003479,
                1. / 12.,
            ],
        }
    }
}
