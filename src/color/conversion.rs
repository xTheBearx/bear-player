//! Convert planar signals and tone map HDR for an SDR display.

use super::*;

impl Signal {
    pub(super) fn wide(self) -> bool {
        self.primaries == 9 || self.matrix == 9
    }
    #[inline(always)]
    pub(super) fn mixing(self, depth: usize) -> Mixing {
        let scale = (1u32 << (depth - 8)) as f32;
        let top = ((1u32 << depth) - 1) as f32;
        let (kr, kb) = match self.matrix {
            1 => (0.2126, 0.0722),
            4 => (0.30, 0.11),
            7 => (0.212, 0.087),
            9 | 10 => (0.2627, 0.0593),
            _ => (0.299, 0.114),
        };
        let kg = 1. - kr - kb;
        let (black, yr, cr) = if self.full {
            (0., top, top)
        } else {
            (16. * scale, 219. * scale, 224. * scale)
        };
        let (gain, tint) = (255. / yr, 255. / cr);
        let weights = if self.matrix == 8 {
            [[-1., 1.], [1., 0.], [-1., -1.]]
        } else {
            [
                [0., 2. * (1. - kr)],
                [-2. * kb * (1. - kb) / kg, -2. * kr * (1. - kr) / kg],
                [2. * (1. - kb), 0.],
            ]
        }
        .map(|v: [f32; 2]| v.map(|x| x * tint));
        Mixing {
            black,
            half: 128. * scale,
            gain,
            weights,
            luma: [kr, kg, kb],
        }
    }
    pub(crate) fn custom(self) -> bool {
        self.full
            || matches!(self.matrix, 1 | 4 | 7 | 8 | 9 | 10)
            || matches!(self.transfer, 16 | 18)
    }
    #[cfg(test)]
    pub(crate) fn rgb(self, data: &[u8], w: usize, h: usize, shift: usize) -> Option<Vec<u8>> {
        self.convert(data, w, h, 8 + shift, Chroma::C420)
    }
    /// Convert a planar picture to interleaved 8-bit RGB. Samples deeper than
    /// eight bits are little-endian 16-bit words.
    pub(crate) fn convert(
        self,
        data: &[u8],
        w: usize,
        h: usize,
        depth: usize,
        chroma: Chroma,
    ) -> Option<Vec<u8>> {
        let bytes = if depth == 8 { 1 } else { 2 };
        if !(8..=16).contains(&depth) || w == 0 || data.len() != chroma.samples(w, h) * bytes {
            return None;
        }
        if depth == 8 && !self.custom() && chroma == Chroma::C420 {
            return Some(rgb420(data, w, h));
        }
        let mut out = vec![0; w * h * 3];
        let threads = if w * h < 1 << 19 {
            1
        } else {
            crate::pool::threads().min(4)
        };
        let part = h.div_ceil(threads);
        std::thread::scope(|scope| {
            for (i, rows) in out.chunks_mut(part * w * 3).enumerate() {
                let mut work = move || self.rows(data, (w, h), depth, chroma, i * part, rows);
                if threads == 1 {
                    work()
                } else {
                    scope.spawn(work);
                }
            }
        });
        Some(out)
    }
    fn rows(
        self,
        data: &[u8],
        size: (usize, usize),
        depth: usize,
        chroma: Chroma,
        first: usize,
        out: &mut [u8],
    ) {
        #[cfg(target_arch = "x86_64")]
        {
            #[target_feature(enable = "avx2")]
            pub(super) fn wide(
                s: Signal,
                data: &[u8],
                size: (usize, usize),
                depth: usize,
                chroma: Chroma,
                first: usize,
                out: &mut [u8],
            ) {
                s.lines(data, size, depth, chroma, first, out)
            }
            if is_x86_feature_detected!("avx2") {
                // SAFETY: the processor supports AVX2.
                return unsafe { wide(self, data, size, depth, chroma, first, out) };
            }
        }
        self.lines(data, size, depth, chroma, first, out)
    }
    #[inline(always)]
    fn lines(
        self,
        data: &[u8],
        (w, h): (usize, usize),
        depth: usize,
        chroma: Chroma,
        first: usize,
        out: &mut [u8],
    ) {
        let bytes = if depth == 8 { 1 } else { 2 };
        let factors = chroma.factors();
        let Mixing {
            black,
            half,
            gain,
            weights,
            luma,
        } = self.mixing(depth);
        let load = |at: usize, step: usize, line: &mut [f32], bias: f32| {
            let words = data[bytes * at..].as_chunks::<2>().0;
            let words = words.iter().map(|&b| u16::from_le_bytes(b) as f32 - bias);
            if bytes == 2 {
                spread(line, step, words)
            } else {
                spread(line, step, data[at..].iter().map(|&b| b as f32 - bias))
            }
        };
        let hdr = matches!(self.transfer, 16 | 18);
        let mut lines = [vec![0f32; w], vec![0f32; w], vec![0f32; w]];
        let mut levels = [vec![0u8; w], vec![0; w], vec![0; w]];
        for (i, pixels) in out.chunks_exact_mut(w * 3).enumerate() {
            let y = first + i;
            let [a, b, c] = &mut lines;
            if chroma == Chroma::Rgb {
                let levels = if self.full { 0. } else { black };
                load(w * (2 * h + y), 1, a, levels);
                load(w * y, 1, b, levels);
                load(w * (h + y), 1, c, levels);
                for v in [&mut *a, &mut *b, &mut *c] {
                    for v in v {
                        *v *= gain
                    }
                }
            } else {
                load(w * y, 1, a, black);
                if let Some((dx, dy)) = factors {
                    let step = w.div_ceil(dx);
                    let at = w * h + y / dy * step;
                    load(at, dx, b, half);
                    load(at + step * h.div_ceil(dy), dx, c, half);
                } else {
                    b.fill(0.);
                    c.fill(0.);
                }
                for ((a, b), c) in a.iter_mut().zip(b.iter_mut()).zip(c.iter_mut()) {
                    let y = *a * gain;
                    let (u, v) = (*b, *c);
                    *a = y + weights[0][0] * u + weights[0][1] * v;
                    *b = y + weights[1][0] * u + weights[1][1] * v;
                    *c = y + weights[2][0] * u + weights[2][1] * v;
                }
            }
            if hdr {
                self.tone(&mut lines, luma);
            }
            for (o, v) in levels.iter_mut().zip(&lines) {
                for (o, v) in o.iter_mut().zip(v) {
                    *o = display_byte(*v);
                }
            }
            let [a, b, c] = &levels;
            for (((p, a), b), c) in pixels
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(a)
                .zip(b)
                .zip(c)
            {
                *p = [*a, *b, *c]
            }
        }
    }
    fn tone(self, lines: &mut [Vec<f32>; 3], weights: [f32; 3]) {
        let lut = if self.transfer == 16 { &*PQ } else { &*HLG };
        let wide = self.wide();
        let [a, b, c] = lines;
        for ((a, b), c) in a.iter_mut().zip(b).zip(c) {
            let mut linear =
                [*a, *b, *c].map(|x| lut[(x.clamp(0., 255.) * (4095. / 255.) + 0.5) as usize]);
            if self.transfer == 18 {
                let y: f32 = linear.iter().zip(weights).map(|(v, k)| v * k).sum();
                let gain = GAIN[(y.clamp(0., 1.) * 4095. + 0.5) as usize];
                linear = linear.map(|x| x * gain);
            }
            let [r, g, bl] = linear;
            if wide {
                linear = [
                    1.66049 * r - 0.58764 * g - 0.07285 * bl,
                    -0.12455 * r + 1.13290 * g - 0.00835 * bl,
                    -0.01815 * r - 0.10058 * g + 1.11873 * bl,
                ]
            }
            // A shared highlight knee keeps channel ratios intact.
            // 203 cd/m² diffuse white maps to 80% linear SDR white.
            let peak = linear.into_iter().fold(0f32, f32::max);
            [*a, *b, *c] = linear
                .map(|v| SRGB[((v / (peak + 50.75)).clamp(0., 1.) * 4095. + 0.5) as usize] * 255.);
        }
    }
}
/// Saturating conversion maps NaN to black and clips overshoot.
#[inline]
fn display_byte(value: f32) -> u8 {
    (value + 0.5) as u8
}

#[test]
fn display_limits_match_rounded_saturating_output() {
    let values = [f32::NAN, -1., 0.49, 0.5, 254.5, 255., f32::INFINITY];
    assert_eq!(values.map(display_byte), [0, 0, 0, 1, 255, 255, 255]);
}

/// Fill a line with samples that each cover `step` pixels.
#[inline(always)]
fn spread(line: &mut [f32], step: usize, samples: impl Iterator<Item = f32>) {
    match step {
        1 => line.iter_mut().zip(samples).for_each(|(v, s)| *v = s),
        2 => {
            // The last sample of an odd width covers one pixel.
            let (pairs, last) = line.as_chunks_mut::<2>();
            let mut samples = samples;
            pairs
                .iter_mut()
                .zip(&mut samples)
                .for_each(|(v, s)| *v = [s; 2]);
            if let [v] = last {
                *v = samples.next().unwrap_or(0.)
            }
        }
        _ => line
            .chunks_mut(step)
            .zip(samples)
            .for_each(|(v, s)| v.fill(s)),
    }
}

use std::sync::LazyLock;
fn transfer(f: impl Fn(f64) -> f64) -> Vec<f32> {
    (0..4096).map(|v| f(v as f64 / 4095.) as f32).collect()
}
static PQ: LazyLock<Vec<f32>> = LazyLock::new(|| {
    transfer(|x| {
        let v = x.powf(32. / 2523.);
        10000.
            * ((v - 3424. / 4096.).max(0.) / (2413. / 128. - 2392. / 128. * v)).powf(16384. / 2610.)
    })
});
// The HLG reference display applies a system gamma of 1.2 at 1000 cd/m².
static GAIN: LazyLock<Vec<f32>> = LazyLock::new(|| transfer(|y| 1000. * y.powf(0.2)));
static HLG: LazyLock<Vec<f32>> = LazyLock::new(|| {
    transfer(|v| {
        if v <= 0.5 {
            v * v / 3.
        } else {
            (((v - 0.55991073) / 0.17883277).exp() + 0.28466892) / 12.
        }
    })
});
static SRGB: LazyLock<Vec<f32>> = LazyLock::new(|| {
    transfer(|v| {
        if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1. / 2.4) - 0.055
        }
    })
});
#[test]
fn transfer_vectors() {
    assert!((PQ[(0.5080784f64 * 4095.).round() as usize] - 100.).abs() < 0.2);
    assert!((HLG[4095] - 1.).abs() < 0.00001);
    let p = Signal {
        matrix: 9,
        primaries: 9,
        transfer: 16,
        full: false,
    };
    let y = [64u16, 509, 723, 940, 512, 512];
    let rgb = p
        .rgb(
            &y.into_iter().flat_map(u16::to_le_bytes).collect::<Vec<_>>(),
            2,
            2,
            2,
        )
        .unwrap();
    assert_eq!(rgb[0], 0);
    assert!((210..=214).contains(&rgb[3]));
    assert!(rgb[3] < rgb[6] && rgb[6] < rgb[9]);
    assert!(rgb.chunks(3).all(|v| v[0] == v[1] && v[1] == v[2]));
}
