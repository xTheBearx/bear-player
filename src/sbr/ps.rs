// MPEG-4 parametric stereo. Parameters are decoded in their transmitted
// resolution and interpolated in the hybrid subband domain.
use super::{Bits, Complex, PI, Slot, mul, scale, sub};
const MAP20: &[usize] = &[
    1, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 14, 15, 15, 15, 16, 16, 16, 16, 17, 17,
    17, 17, 17, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18, 19, 19, 19, 19, 19, 19, 19, 19, 19,
    19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19,
];
const MAP34: &[usize] = &[
    0, 1, 2, 3, 4, 5, 6, 6, 7, 2, 1, 0, 10, 10, 4, 5, 6, 7, 8, 9, 10, 11, 12, 9, 14, 11, 12, 13,
    14, 15, 16, 13, 16, 17, 18, 19, 20, 21, 22, 22, 23, 23, 24, 24, 25, 25, 26, 26, 27, 27, 27, 28,
    28, 28, 29, 29, 29, 30, 30, 30, 31, 31, 31, 31, 32, 32, 32, 32, 33, 33, 33, 33, 33, 33, 33, 33,
    33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33,
];
type Matrix = [f64; 4];
#[derive(Default)]
pub(super) struct Stereo {
    iid: Option<usize>,
    icc: Option<usize>,
    extra: bool,
    last: [Vec<i32>; 2],
    history: Vec<Slot>,
    delay: Vec<Vec<Complex>>,
    envelope: Vec<[f64; 3]>,
    links: Vec<[[Complex; 5]; 3]>,
    matrices: Vec<Matrix>,
    env: Vec<(usize, Vec<Matrix>)>,
    wide: bool,
}
fn mode(r: &mut Bits) -> Option<Option<usize>> {
    if !r.flag()? {
        return Some(None);
    }
    let m = r.get(3)?;
    (m < 6).then_some(Some(m))
}
fn mix(level: i32, fine: bool, coherence: i32) -> Matrix {
    let idx = level.unsigned_abs() as usize;
    let db = if fine {
        [0, 2, 4, 6, 8, 10, 13, 16, 19, 22, 25, 30, 35, 40, 45, 50][idx]
    } else {
        [0, 3, 6, 9, 12, 15, 18, 25][idx]
    };
    let ratio = 10f64.powf((level.signum() * db) as f64 / 20.);
    let right = (2. / (1. + ratio * ratio)).sqrt();
    let left = right * ratio;
    let rho = [1f64, 0.937, 0.84118, 0.60092, 0.36764, 0., -0.589, -1.][coherence as usize];
    let a = rho.acos() * 0.5;
    let b = a * (right - left) / 2f64.sqrt();
    [
        left * (a + b).cos(),
        right * (b - a).cos(),
        left * (a + b).sin(),
        right * (b - a).sin(),
    ]
}
impl Stereo {
    pub fn parse(&mut self, r: &mut Bits) -> Option<()> {
        if r.flag()? {
            let old = self.iid;
            self.iid = mode(r)?;
            if old.is_some_and(|m| m >= 3) != self.iid.is_some_and(|m| m >= 3) {
                self.last[0].clear()
            }
            self.icc = mode(r)?;
            self.extra = r.flag()?;
        }
        let variable = r.flag()?;
        let count = [[0, 1, 2, 4], [1, 2, 3, 4]][variable as usize][r.get(2)?];
        let mut ends = vec![];
        for i in 1..=count {
            let end = if variable {
                1 + r.get(5)?
            } else {
                32 * i / count
            };
            if end <= ends.last().copied().unwrap_or(0) {
                return None;
            }
            ends.push(end)
        }
        let fine = self.iid.is_some_and(|m| m >= 3);
        let mut values = [vec![], vec![]];
        self.wide = false;
        for (ch, mode) in [self.iid, self.icc].into_iter().enumerate() {
            let bands = mode.map_or(0, |m| [10, 20, 34][m % 3]);
            self.wide |= bands == 34;
            self.last[ch].resize(bands, 0);
            let (book, offset) = if ch == 1 {
                (73, 7)
            } else if fine {
                (69, 30)
            } else {
                (71, 14)
            };
            for _ in 0..count {
                let dt = bands > 0 && r.flag()?;
                let mut val = 0;
                for x in &mut self.last[ch] {
                    val = if dt { *x } else { val } + r.code(book + dt as usize)? as i32 - offset;
                    if val.abs() > offset / if ch == 0 { 2 } else { 1 } || ch == 1 && val < 0 {
                        return None;
                    }
                    *x = val;
                }
                values[ch].push(self.last[ch].clone())
            }
            if count == 0 {
                values[ch].push(self.last[ch].clone())
            }
        }
        if self.extra {
            let mut n = r.get(4)?;
            if n == 15 {
                n += r.get(8)?
            }
            r.skip(8 * n)?; // Phase extension is optional for IID/ICC reconstruction.
        }
        if ends.is_empty() {
            ends.push(32)
        }
        *ends.last_mut()? = 32;
        self.env.clear();
        let size = if self.wide { 34 } else { 20 };
        for (i, end) in ends.into_iter().enumerate() {
            let matrix = (0..size)
                .map(|k| {
                    let get = |j: usize| {
                        let v = &values[j][i];
                        v.get(k * v.len() / size).copied().unwrap_or(0)
                    };
                    mix(get(0), fine, get(1))
                })
                .collect();
            self.env.push((end, matrix))
        }
        Some(())
    }
    pub fn process(&mut self, slots: &[Slot]) -> [Vec<Slot>; 2] {
        let map = if self.wide { MAP34 } else { MAP20 };
        let mut out = [vec![[[0.; 2]; 64]; 32], vec![[[0.; 2]; 64]; 32]];
        self.history.resize(6, [[0.; 2]; 64]);
        self.history.extend_from_slice(slots);
        self.links.resize(map.len(), [[[0.; 2]; 5]; 3]);
        self.delay.resize_with(map.len(), || vec![[0.; 2]; 14]);
        self.matrices
            .resize(if self.wide { 34 } else { 20 }, [1., 1., 0., 0.]);
        self.envelope.resize(self.matrices.len(), [0.; 3]);
        let mut begin = 0;
        for (end, target) in &self.env {
            for t in begin..*end {
                let fade = (t + 1 - begin) as f64 / (end - begin) as f64;
                let mut hybrid = Vec::with_capacity(map.len());
                let mut power = [0.; 34];
                for k in 0..64 {
                    let bands = if self.wide {
                        [12, 8, 4, 4, 4].get(k).copied()
                    } else {
                        [8, 2, 2].get(k).copied()
                    }
                    .unwrap_or(1);
                    let mut subbands = [[0.; 2]; 12];
                    if bands == 1 {
                        subbands[0] = slots[t][k]
                    } else {
                        let taps = match bands {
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
                        };
                        for i in 0..bands {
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
                                subbands[i] = sub(subbands[i], scale(sample, -1.));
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
                    }
                    let n = if !self.wide && k == 0 { 6 } else { bands };
                    for &direct in &subbands[..n] {
                        power[map[hybrid.len()]] += super::norm(direct);
                        hybrid.push((k, direct));
                    }
                }
                // Suppress the decorrelated path immediately following a transient.
                let mut transient = [1.; 34];
                for (i, [peak, mean, decay]) in self.envelope.iter_mut().enumerate() {
                    *peak = power[i].max(*peak * 0.765928338);
                    *mean += 0.25 * (power[i] - *mean);
                    *decay += 0.25 * (*peak - power[i] - *decay);
                    if *decay * 1.5 > *mean {
                        transient[i] = *mean / (*decay * 1.5)
                    }
                }
                for (index, (k, direct)) in hybrid.into_iter().enumerate() {
                    let band = map[index];
                    let line = &mut self.delay[index];
                    let lag = if k < 23 {
                        2
                    } else if k < 35 {
                        14
                    } else {
                        1
                    };
                    let delayed = line[lag - 1];
                    line.rotate_right(1);
                    line[0] = direct;
                    // Serial all-pass sections with frequency dependent decay.
                    let mut diffuse = delayed;
                    if lag == 2 {
                        let center = if self.wide {
                            [
                                2, 6, 10, 14, 18, 22, 26, 30, 34, -10, -6, -2, 51, 57, 15, 21, 27,
                                33, 39, 45, 54, 66, 78, 42, 102, 66, 78, 90, 102, 114, 126, 90,
                            ]
                            .get(index)
                            .map(|&i| i as f64 / 24.)
                        } else {
                            [-3, -1, 1, 3, 5, 7, 10, 14, 18, 22]
                                .get(index)
                                .map(|&i| i as f64 / 8.)
                        }
                        .unwrap_or(k as f64 + 0.5);
                        let rotate = |delay: f64, x: Complex| {
                            let angle = -PI * delay * center;
                            mul(x, [angle.cos(), angle.sin()])
                        };
                        diffuse = rotate(0.39, diffuse);
                        let slope = (1.
                            - 0.05 * index.saturating_sub(if self.wide { 32 } else { 10 }) as f64)
                            .max(0.);
                        for (i, delay) in [0.43, 0.75, 0.347].into_iter().enumerate() {
                            let state = &mut self.links[index][i];
                            let a = slope * [0.65143906, 0.56471812, 0.48954166][i];
                            let result = sub(rotate(delay, state[i + 2]), scale(diffuse, a));
                            state.rotate_right(1);
                            state[0] = sub(diffuse, scale(result, -a));
                            diffuse = result;
                        }
                    }
                    let gain =
                        |i: usize| self.matrices[band][i] * (1. - fade) + target[band][i] * fade;
                    for ch in 0..2 {
                        for j in 0..2 {
                            out[ch][t][k][j] +=
                                direct[j] * gain(ch) + diffuse[j] * gain(2 + ch) * transient[band]
                        }
                    }
                }
            }
            self.matrices.clone_from(target);
            begin = *end;
        }
        self.history = self.history[32..38].to_vec();
        out
    }
}
