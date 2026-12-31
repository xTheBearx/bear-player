//! Route CELT-only frames and combine the SILK and CELT frequency bands.
use super::{Decoder, Range, celt, framing::Frames};

type Stereo = [f64; 2];
type Coefficients = [[f64; 27]; 6];

struct Extra<'a> {
    at_start: bool,
    mode: u8,
    bytes: &'a [u8],
}

#[derive(Default)]
struct Bands {
    upper: Option<Vec<Stereo>>,
    transition: Option<(bool, Vec<Stereo>)>,
}

impl Decoder {
    pub(super) fn packet(&mut self, packet: Frames<'_>) -> Option<Vec<Stereo>> {
        let (toc, parts, n) = packet;
        let each = n / parts.len();
        let mut out = Vec::with_capacity(n);
        if toc >= 128 {
            self.celt_packet(toc, parts, each, &mut out)?;
        } else {
            let bw = ((toc >> 5) as usize).min(2);
            self.bandwidth(bw);
            let factor = [6, 4, 3][bw];
            let coeff = coefficients(factor, [30., 36., 36.][bw]);
            for part in parts {
                if part.is_empty() {
                    out.resize(out.len() + each, [0.; 2]);
                    self.tail.fill([0.; 2]);
                    continue;
                }
                let mut r = Range::new(part);
                let raw = self.decode(toc, &mut r)?;
                let bands = self.bands(toc, r, bw)?;
                self.combine(raw, &coeff[..factor], bands, &mut out);
            }
        }
        (out.len() == n).then_some(out)
    }

    fn celt_packet(
        &mut self,
        toc: u8,
        parts: Vec<&[u8]>,
        each: usize,
        out: &mut Vec<Stereo>,
    ) -> Option<()> {
        if self.band.take().is_some() && !self.primed {
            self.celt = Default::default();
        }
        self.primed = false;
        self.hybrid = false;
        for part in parts {
            if part.is_empty() {
                // Discontinuous transmission: nothing to hear.
                out.resize(out.len() + each, [0.; 2]);
            } else {
                out.extend(self.celt.frame(toc, part)?);
            }
        }
        Some(())
    }

    fn bandwidth(&mut self, bw: usize) {
        if self.band != Some(bw) {
            *self = Self {
                celt: std::mem::take(&mut self.celt),
                band: Some(bw),
                tail: vec![[0.; 2]; 28],
                ..Default::default()
            }
        }
    }

    fn bands(&mut self, toc: u8, mut r: Range, bw: usize) -> Option<Bands> {
        let hybrid = toc >= 96;
        let extra = if r.has_extra(hybrid) {
            Some(r.extra(toc, bw)?)
        } else {
            None
        };
        let mut bands = Bands::default();
        if let Some(front) = extra.as_ref().filter(|e| e.at_start) {
            let frame = self.celt.frame(front.mode, front.bytes)?;
            bands.transition = Some((true, frame));
        }
        if hybrid {
            if !self.hybrid {
                self.celt = Default::default();
            }
            bands.upper = Some(self.celt.decode(toc, r)?);
        }
        self.hybrid = hybrid;
        self.primed = false;
        if let Some(end) = extra.filter(|e| !e.at_start) {
            self.celt = Default::default();
            let frame = self.celt.frame(end.mode, end.bytes)?;
            bands.transition = Some((false, frame));
            self.primed = true;
        }
        Some(bands)
    }

    fn combine(
        &mut self,
        raw: Vec<Stereo>,
        coeff: &[[f64; 27]],
        bands: Bands,
        out: &mut Vec<Stereo>,
    ) {
        let first = out.len();
        let samples = raw.len() * coeff.len();
        let mut x = std::mem::take(&mut self.tail);
        x.extend(raw.into_iter().map(|v| v.map(|a| a.clamp(-1., 1.))));
        for i in 28..x.len() {
            for row in coeff {
                let j = out.len() - first;
                out.push(std::array::from_fn(|c| {
                    let v = row
                        .iter()
                        .enumerate()
                        .map(|(k, h)| x[i - k][c] * h)
                        .sum::<f64>();
                    bands.blend(v, j, c, samples)
                }));
            }
        }
        self.tail = x[x.len() - 28..].to_vec();
    }
}

// RFC 6716 section 4.5.1. A redundant 5 ms CELT frame occupies the
// packet tail, outside the shared SILK and CELT bit budget.
impl<'a> Range<'a> {
    fn has_extra(&mut self, hybrid: bool) -> bool {
        let needed = if hybrid { 37 } else { 17 };
        let enough = self.tell() + needed <= self.data.len() as i32 * 8;
        enough && (!hybrid || self.flag(12))
    }

    fn extra(&mut self, toc: u8, bw: usize) -> Option<Extra<'a>> {
        let at_start = self.flag(1);
        let len = if toc >= 96 {
            2 + self.uint(256) as usize
        } else {
            self.data
                .len()
                .checked_sub((self.tell() as usize).div_ceil(8))?
        };
        let split = self.data.len().checked_sub(len)?;
        if split * 8 < self.tell() as usize {
            return None;
        }
        let (payload, bytes) = self.data.split_at(split);
        self.data = payload;
        let mode = if toc >= 96 {
            if toc & 16 == 0 { 2 } else { 3 }
        } else {
            usize::from(bw != 0)
        };
        Some(Extra {
            at_start,
            mode: 136 | (mode as u8) << 5 | (toc & 4),
            bytes,
        })
    }
}

impl Bands {
    fn blend(&self, v: f64, j: usize, c: usize, samples: usize) -> f64 {
        let y = v + self.upper.as_ref().map_or(0., |x| x[j][c]);
        let Some((front, frame)) = &self.transition else {
            return y;
        };
        if *front && j < 120 {
            frame[j][c]
        } else if *front && j < 240 {
            let w = celt::window(j - 120).powi(2);
            y * w + frame[j][c] * (1. - w)
        } else if !*front && j + 120 >= samples {
            let k = j + 120 - samples;
            let w = celt::window(k).powi(2);
            y * (1. - w) + frame[120 + k][c] * w
        } else {
            y
        }
    }
}

// Windowed sinc interpolation with a causal delay in 48 kHz samples.
fn coefficients(factor: usize, delay: f64) -> Coefficients {
    let mut coeff = [[0.; 27]; 6];
    for (p, row) in coeff[..factor].iter_mut().enumerate() {
        let mut sum = 0.;
        for (k, h) in row.iter_mut().enumerate() {
            let t = k as f64 + (p as f64 - delay) / factor as f64;
            let x = t * std::f64::consts::PI;
            if t.abs() >= delay / factor as f64 {
                continue;
            }
            let sinc = if x == 0. { 1. } else { x.sin() / x };
            *h = sinc * (0.5 + 0.5 * (x * factor as f64 / delay).cos());
            sum += *h;
        }
        for h in row {
            *h /= sum;
        }
    }
    coeff
}

#[test]
fn transitions_affect_only_the_declared_overlap() {
    let mut bands = Bands {
        upper: Some(vec![[0.25; 2]; 480]),
        transition: Some((true, vec![[1.; 2]; 240])),
    };
    assert_eq!(bands.blend(0.25, 119, 0, 480), 1.);
    assert_eq!(bands.blend(0.25, 240, 1, 480), 0.5);
    bands.transition.as_mut().unwrap().0 = false;
    assert_eq!(bands.blend(0.25, 359, 0, 480), 0.5);
    assert!(bands.blend(0.25, 479, 0, 480) > 0.99);
}

#[test]
fn all_resampling_phases_preserve_a_constant_signal() {
    for (factor, delay) in [(6, 30.), (4, 36.), (3, 36.)] {
        for row in &coefficients(factor, delay)[..factor] {
            assert!((row.iter().sum::<f64>() - 1.).abs() < 1e-12);
        }
    }
}
