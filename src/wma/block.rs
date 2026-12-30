//! WMA Standard block gains, scale envelopes and spectral reconstruction.
use super::{Bits, History, Track, aac, envelope};

type NoiseBands = Vec<(usize, usize, i32)>;

struct Gain {
    width: usize,
    level: f64,
    normalization: f64,
    dither: f64,
}

impl Gain {
    fn read(b: &mut Bits, track: &Track, n: usize) -> Option<Self> {
        let mut gain = 1;
        loop {
            let part = b.get(7)?;
            gain += part;
            if gain > 255 {
                return None;
            }
            if part != 127 {
                break;
            }
        }
        let width = match gain {
            1..=14 => 13,
            15..=31 => 12,
            32..=39 => 11,
            40..=44 => 10,
            _ => 9,
        };
        let normalization = if track.v1 { (n as f64 / 2.).sqrt() } else { 1. } / 32768.;
        let level = 10f64.powf(gain as f64 / 20.) * normalization;

        Some(Self {
            width,
            level,
            normalization,
            dither: if track.lsp { 0.04 } else { 0.02 },
        })
    }
}

// One cycle of normalized WMA dither in our inverse transform's polarity.
static NOISE: std::sync::LazyLock<Vec<f64>> = std::sync::LazyLock::new(|| {
    let mut seed = 1u32;
    (0..8192)
        .map(|_| {
            seed = seed.wrapping_mul(314159).wrapping_add(1);
            -(seed as i32 as f64) * 3f64.sqrt() / 2147483648.
        })
        .collect()
});
// Substituted bands occupy no run/level positions. Restore them while
// reading the compacted values from right to left, then add dither at
// the absolute transform bin. Gain is relative to the last replaced band.
fn substitute(
    spectrum: &mut [f64],
    stop: usize,
    bands: &[(usize, usize, i32)],
    start: usize,
    gain: &Gain,
    scale: impl Fn(usize) -> f64,
) {
    let Gain {
        level,
        normalization,
        dither,
        ..
    } = *gain;
    let energy = |&(a, b, _): &(usize, usize, i32)| {
        (a..b).map(|i| scale(i).powi(2)).sum::<f64>() / (b - a) as f64
    };
    let reference = bands.last().map(energy).unwrap_or(1.);
    let mut source = stop - bands.iter().map(|(a, b, _)| b - a).sum::<usize>();
    let noise = |j: usize| NOISE[(start + j) % 8192];
    let mut j = stop;
    for band in bands.iter().rev() {
        let &(a, b, gain) = band;
        while j > b {
            j -= 1;
            source -= 1;
            spectrum[j] = (spectrum[source] + noise(j) * dither) * level * scale(j);
        }
        let weight =
            (energy(band) / reference).sqrt() * 10f64.powf(gain as f64 / 20.) * normalization;
        while j > a {
            j -= 1;
            spectrum[j] = noise(j) * weight * scale(j)
        }
    }
    for (i, x) in spectrum[..j].iter_mut().enumerate() {
        *x = (*x + noise(i) * dither) * level * scale(i);
    }
    let tail = level * scale(stop - 1) * dither;
    for (i, x) in spectrum[stop..].iter_mut().enumerate() {
        *x = noise(i + stop) * tail
    }
}

struct Block {
    n: usize,
    gain: Gain,
    coded: usize,
    filled: usize,
    high: [NoiseBands; 2],
    ms: bool,
}

fn read_bands(b: &mut Bits, bands: &[usize], mut start: usize, stop: usize) -> Option<NoiseBands> {
    let mut high = Vec::new();
    for &end in bands {
        let end = end.min(stop);
        if start < end {
            if b.flag()? {
                high.push((start, end, 0i32))
            }
            start = end;
        }
    }

    Some(high)
}

impl Track {
    fn noise_bands(
        &self,
        b: &mut Bits,
        n: usize,
        bands: &[usize],
        stop: usize,
        used: [bool; 2],
    ) -> Option<[NoiseBands; 2]> {
        let compact = self.compact_noise && n < self.n;
        let mut high = [vec![], vec![]];
        if let Some(percent) = self.noise.filter(|_| !compact) {
            for c in 0..self.channels {
                if used[c] {
                    high[c] = read_bands(b, bands, (n * percent + 50) / 100, stop)?;
                }
            }
            for group in &mut high {
                let mut value = 0;
                for (i, (_, _, v)) in group.iter_mut().enumerate() {
                    value = if i == 0 {
                        b.get(7)? as i32 - 19
                    } else {
                        value + b.code(112)? as i32 - 18
                    };
                    *v = value;
                }
            }
        }

        Some(high)
    }
    fn scales(
        &self,
        b: &mut Bits,
        n: usize,
        envelope_bands: &[usize],
        used: [bool; 2],
        scales: &mut [Vec<f32>; 2],
    ) -> Option<()> {
        let fresh = n == self.n || b.flag()?;
        for c in 0..self.channels {
            if !used[c] || !fresh {
                continue;
            }
            scales[c].clear();
            if self.lsp {
                envelope(b, self.n, n, &mut scales[c])?;
                continue;
            }
            let mut exp = 36i32;
            for &end in envelope_bands {
                if self.v1 && scales[c].is_empty() {
                    exp = b.get(5)? as i32 + 10
                } else {
                    exp += b.code(17)? as i32 - 60;
                }
                if !(-60..=95).contains(&exp) {
                    return None;
                }
                scales[c].resize(end, 10f32.powf(exp as f32 / 16.));
            }
        }

        Some(())
    }
    fn coefficients(
        &self,
        b: &mut Bits,
        block: &Block,
        c: usize,
        reconstruct: bool,
    ) -> Option<Vec<f64>> {
        let Block {
            n,
            coded,
            ms,
            ref high,
            ..
        } = *block;
        let width = block.gain.width;
        let mut spectrum = vec![0.; if reconstruct { n } else { 0 }];
        let mut k = if self.v1 { 3 } else { 0 };
        let stop = coded - high[c].iter().map(|&(a, b, _)| b - a).sum::<usize>();
        while k < stop {
            let (run, mag) = match b.code(self.book + usize::from(ms && c == 1))? {
                0 => break,
                1 => {
                    let mag = b.get(width)?;
                    // The escape field keeps its full-frame width
                    // even for a short transform. The position is
                    // still bounded by this block's coded bins.
                    (b.get(self.n.ilog2() as usize)?, mag)
                }
                symbol if self.book >= 108 => ((symbol - 1) >> 9, (symbol - 1) & 511),
                symbol => ((symbol - 1) >> 8, (symbol - 1) & 255),
            };
            k += run;
            if k >= stop {
                return None;
            }
            let sign = if b.flag()? { -1. } else { 1. };
            if reconstruct {
                spectrum[k] = sign * mag as f64;
            }
            k += 1;
        }

        Some(spectrum)
    }
    fn retain(&self, spectrum: &mut [f64], filled: usize, prior: &mut Vec<f64>) {
        let n = spectrum.len();
        // After a transition to a shorter block the bins
        // beyond its noise tail keep the most recent values
        // at those positions. Only short windows read them.
        prior.resize(self.n / 2, 0.);
        if filled < n {
            // The inverse transform divides by its length.
            // Store normalized values across size changes.
            for (dst, &src) in spectrum[filled..].iter_mut().zip(&prior[filled..n]) {
                *dst = src * n as f64;
            }
        }
        let keep = filled.min(prior.len());
        for (dst, &src) in prior[..keep].iter_mut().zip(spectrum.iter()) {
            *dst = src / n as f64;
        }
    }
    fn channel(
        &self,
        b: &mut Bits,
        h: &mut History,
        block: &Block,
        c: usize,
        out: &mut [[f64; 2]],
    ) -> Option<()> {
        let Block {
            n,
            coded,
            filled,
            ref high,
            ..
        } = *block;
        let level = block.gain.level;
        let render = !out.is_empty();
        let scales = &h.scales;
        let peak = scales[c].iter().copied().reduce(f32::max)? as f64;
        let reconstruct = render || self.compact_noise;

        let mut spectrum = self.coefficients(b, block, c, reconstruct)?;
        let start = h.noise_pos;
        if self.noise.is_some() {
            h.noise_pos = (start + filled) % 8192;
        }
        if reconstruct {
            // With no noise bands, WMA1 starts the scale envelope
            // at its first coded bin, after the three omitted bins.
            let scale = |j: usize| {
                scales[c][(if self.v1 && self.noise.is_none() {
                    j.saturating_sub(3)
                } else {
                    j
                }) * scales[c].len()
                    / n] as f64
                    / peak
            };
            if self.noise.is_some() {
                substitute(
                    &mut spectrum[..filled],
                    coded,
                    &high[c],
                    start,
                    &block.gain,
                    scale,
                );
            } else {
                for (i, x) in spectrum.iter_mut().enumerate() {
                    *x *= level * scale(i)
                }
            }
            if self.compact_noise {
                self.retain(&mut spectrum, filled, &mut h.retained[c]);
            }
        }
        if render {
            for (j, x) in aac::inverse(&spectrum).into_iter().enumerate() {
                out[j][c] = x * 2.;
            }
        }

        Some(())
    }
    pub(super) fn block(
        &self,
        b: &mut Bits,
        h: &mut History,
        n: usize,
        render: bool,
    ) -> Option<Vec<[f64; 2]>> {
        let stereo = self.channels == 2;
        let ms = stereo && b.flag()?;
        let used = [b.flag()?, stereo && b.flag()?];
        let mut out = vec![[0.; 2]; if render { n * 2 } else { 0 }];
        if !used.contains(&true) {
            return Some(out);
        }
        h.active_blocks = h.active_blocks.wrapping_add(1);

        let gain = Gain::read(b, self, n)?;
        // Noise flags always follow the current window's frequency
        // grid, independent of which exponent envelope is in use.
        let shift = (self.n / n).ilog2() as usize;
        let bands = self.bands.get(shift)?;
        let envelope_bands = self.alternate.get(shift).unwrap_or(bands);
        // The upper coded bin is rounded once at full resolution.
        let stop = (self.n - self.n * 9 / 100) / (self.n / n);
        let compact = self.compact_noise && n < self.n;
        #[cfg(feature = "wma-trace")]
        if render && self.v1 && n < self.n {
            crate::wma_trace::record(if self.lsp {
                "wma1-short-lsp"
            } else {
                "wma1-short-vlc"
            });
            if compact {
                crate::wma_trace::record("wma1-compact-noise");
            }
            if !self.alternate.is_empty() {
                crate::wma_trace::record("wma1-alternate-vlc");
            }
        }
        let coded = if compact {
            (n * self.noise? + 50) / 100
        } else {
            stop
        };
        let filled = coded + (n - stop);

        let high = self.noise_bands(b, n, bands, stop, used)?;
        self.scales(b, n, envelope_bands, used, &mut h.scales)?;
        let block = Block {
            n,
            gain,
            coded,
            filled,
            high,
            ms,
        };
        for (c, &active) in used.iter().enumerate().take(self.channels) {
            if active {
                self.channel(b, h, &block, c, &mut out)?;
            }
            // In v1 stereo, each channel ends at the next byte boundary
            // in the original packet, including its superframe header.
            if self.v1 && stereo {
                b.skip((8 - b.pos % 8) % 8)?
            }
        }
        for x in &mut out {
            if ms {
                *x = [x[0] + x[1], x[0] - x[1]]
            } else if !stereo {
                x[1] = x[0]
            }
        }
        Some(out)
    }
}
