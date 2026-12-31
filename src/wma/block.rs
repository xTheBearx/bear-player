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
struct Scaling<'a> {
    values: &'a [f32],
    peak: f64,
    n: usize,
    skip: usize,
}

impl<'a> Scaling<'a> {
    fn new(track: &Track, n: usize, values: &'a [f32]) -> Option<Self> {
        Some(Self {
            values,
            peak: values.iter().copied().reduce(f32::max)? as f64,
            n,
            // WMA1 skips the first three bins on streams without noise.
            skip: if track.v1 && track.noise.is_none() {
                3
            } else {
                0
            },
        })
    }

    fn value(&self, j: usize) -> f64 {
        let at = j.saturating_sub(self.skip) * self.values.len() / self.n;
        self.values[at] as f64 / self.peak
    }
    fn energy(&self, &(a, b, _): &(usize, usize, i32)) -> f64 {
        (a..b).map(|i| self.value(i).powi(2)).sum::<f64>() / (b - a) as f64
    }
}

struct Coding {
    n: usize,
    used: [bool; 2],
    ms: bool,
}

struct Block {
    n: usize,
    gain: Gain,
    coded: usize,
    filled: usize,
    high: [NoiseBands; 2],
    ms: bool,
}

impl Block {
    fn bins(&self, c: usize) -> usize {
        self.coded - self.high[c].iter().map(|&(a, b, _)| b - a).sum::<usize>()
    }
    // Substituted bands occupy no run/level positions. Restore them from
    // right to left. Gain is relative to the last replaced band.
    fn substitute(&self, c: usize, spectrum: &mut [f64], start: usize, scale: &Scaling) {
        let stop = self.coded;
        let bands = &self.high[c];
        let gain = &self.gain;
        let reference = bands.last().map(|b| scale.energy(b)).unwrap_or(1.);
        let mut source = self.bins(c);
        let noise = |j: usize| NOISE[(start + j) % 8192];
        let mut j = stop;
        for band in bands.iter().rev() {
            let &(a, b, db) = band;
            while j > b {
                j -= 1;
                source -= 1;
                spectrum[j] =
                    (spectrum[source] + noise(j) * gain.dither) * gain.level * scale.value(j);
            }
            let weight = (scale.energy(band) / reference).sqrt()
                * 10f64.powf(db as f64 / 20.)
                * gain.normalization;
            while j > a {
                j -= 1;
                spectrum[j] = noise(j) * weight * scale.value(j);
            }
        }
        for (i, x) in spectrum[..j].iter_mut().enumerate() {
            *x = (*x + noise(i) * gain.dither) * gain.level * scale.value(i);
        }
        self.noise_tail(spectrum, scale, noise);
    }

    fn noise_tail(&self, spectrum: &mut [f64], scale: &Scaling, noise: impl Fn(usize) -> f64) {
        let stop = self.coded;
        let gain = &self.gain;
        let tail = gain.level * scale.value(stop - 1) * gain.dither;
        for (i, x) in spectrum[stop..].iter_mut().enumerate() {
            *x = noise(i + stop) * tail
        }
    }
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

fn read_gains(b: &mut Bits, high: &mut [NoiseBands]) -> Option<()> {
    for group in high {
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
    Some(())
}

impl Track {
    fn noise_bands(
        &self,
        b: &mut Bits,
        coding: &Coding,
        bands: &[usize],
        stop: usize,
    ) -> Option<[NoiseBands; 2]> {
        let Coding { n, used, .. } = *coding;
        let compact = self.compact_noise && n < self.n;
        let mut high = [vec![], vec![]];
        if let Some(percent) = self.noise.filter(|_| !compact) {
            for c in 0..self.channels {
                if used[c] {
                    high[c] = read_bands(b, bands, (n * percent + 50) / 100, stop)?;
                }
            }
            read_gains(b, &mut high)?;
        }

        Some(high)
    }
    fn scales(
        &self,
        b: &mut Bits,
        coding: &Coding,
        envelope_bands: &[usize],
        scales: &mut [Vec<f32>; 2],
    ) -> Option<()> {
        let Coding { n, used, .. } = *coding;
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
            self.exponents(b, envelope_bands, &mut scales[c])?;
        }

        Some(())
    }
    fn exponents(
        &self,
        b: &mut Bits,
        envelope_bands: &[usize],
        values: &mut Vec<f32>,
    ) -> Option<()> {
        let mut exp = 36i32;
        for &end in envelope_bands {
            if self.v1 && values.is_empty() {
                exp = b.get(5)? as i32 + 10
            } else {
                exp += b.code(17)? as i32 - 60;
            }
            if !(-60..=95).contains(&exp) {
                return None;
            }
            values.resize(end, 10f32.powf(exp as f32 / 16.));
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
        let width = block.gain.width;
        let mut spectrum = vec![0.; if reconstruct { block.n } else { 0 }];
        let mut k = if self.v1 { 3 } else { 0 };
        let stop = block.bins(c);
        while k < stop {
            let symbol = b.code(self.book + usize::from(block.ms && c == 1))?;
            if symbol == 0 {
                break;
            }
            let (run, mag) = self.run_level(b, symbol, width)?;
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
    fn run_level(&self, b: &mut Bits, symbol: usize, width: usize) -> Option<(usize, usize)> {
        if symbol == 1 {
            let mag = b.get(width)?;
            // Even short blocks use the full-frame escape width.
            Some((b.get(self.n.ilog2() as usize)?, mag))
        } else {
            let bits = if self.book >= 108 { 9 } else { 8 };
            Some(((symbol - 1) >> bits, (symbol - 1) & ((1 << bits) - 1)))
        }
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
        channel: (&Block, usize),
        out: &mut [[f64; 2]],
    ) -> Option<()> {
        let (block, c) = channel;
        let render = !out.is_empty();
        let scale = Scaling::new(self, block.n, &h.scales[c])?;
        let reconstruct = render || self.compact_noise;
        let mut spectrum = self.coefficients(b, block, c, reconstruct)?;
        let start = h.noise_pos;
        if self.noise.is_some() {
            h.noise_pos = (start + block.filled) % 8192;
        }
        if reconstruct {
            self.scale_spectrum(channel, &mut spectrum, &scale, start);
            if self.compact_noise {
                self.retain(&mut spectrum, block.filled, &mut h.retained[c]);
            }
        }
        if render {
            for (j, x) in aac::inverse(&spectrum).into_iter().enumerate() {
                out[j][c] = x * 2.;
            }
        }
        Some(())
    }

    fn scale_spectrum(
        &self,
        (block, c): (&Block, usize),
        spectrum: &mut [f64],
        scale: &Scaling,
        start: usize,
    ) {
        if self.noise.is_some() {
            block.substitute(c, &mut spectrum[..block.filled], start, scale);
        } else {
            for (i, x) in spectrum.iter_mut().enumerate() {
                *x *= block.gain.level * scale.value(i);
            }
        }
    }

    #[cfg(feature = "wma-trace")]
    fn trace(&self, n: usize, render: bool) {
        let compact = self.compact_noise && n < self.n;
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
    }

    fn spectral_limits(&self, n: usize, _render: bool) -> Option<(usize, usize, usize)> {
        // The upper coded bin is rounded once at full resolution.
        let stop = (self.n - self.n * 9 / 100) / (self.n / n);
        let compact = self.compact_noise && n < self.n;
        #[cfg(feature = "wma-trace")]
        self.trace(n, _render);
        let coded = if compact {
            (n * self.noise? + 50) / 100
        } else {
            stop
        };
        let filled = coded + (n - stop);
        Some((stop, coded, filled))
    }

    fn prepare(
        &self,
        b: &mut Bits,
        h: &mut History,
        coding: &Coding,
        _render: bool,
    ) -> Option<Block> {
        let n = coding.n;
        let gain = Gain::read(b, self, n)?;
        // Noise flags always follow the current window's frequency
        // grid, independent of which exponent envelope is in use.
        let shift = (self.n / n).ilog2() as usize;
        let bands = self.bands.get(shift)?;
        let envelope_bands = self.alternate.get(shift).unwrap_or(bands);
        let (stop, coded, filled) = self.spectral_limits(n, _render)?;
        let high = self.noise_bands(b, coding, bands, stop)?;
        self.scales(b, coding, envelope_bands, &mut h.scales)?;
        Some(Block {
            n,
            gain,
            coded,
            filled,
            high,
            ms: coding.ms,
        })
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

        let block = self.prepare(b, h, &Coding { n, used, ms }, render)?;
        for (c, &active) in used.iter().enumerate().take(self.channels) {
            if active {
                self.channel(b, h, (&block, c), &mut out)?;
            }
            // The original packet, including its header, defines WMA1 byte alignment.
            if self.v1 && stereo {
                b.skip((8 - b.pos % 8) % 8)?
            }
        }
        route(&mut out, ms, stereo);
        Some(out)
    }
}

fn route(out: &mut [[f64; 2]], ms: bool, stereo: bool) {
    for x in out {
        if ms {
            *x = [x[0] + x[1], x[0] - x[1]]
        } else if !stereo {
            x[1] = x[0]
        }
    }
}

#[test]
fn substituted_bands_do_not_shift_retained_coefficients() {
    let block = Block {
        n: 8,
        gain: Gain {
            width: 8,
            level: 2.,
            normalization: 0.,
            dither: 0.,
        },
        coded: 7,
        filled: 8,
        high: [vec![(1, 3, 0), (5, 6, 0)], vec![]],
        ms: false,
    };
    let mut bins = [1., 2., 3., 4., 0., 0., 0., 0.];
    let scale = Scaling {
        values: &[1.; 8],
        peak: 1.,
        n: 8,
        skip: 0,
    };
    block.substitute(0, &mut bins, 8191, &scale);
    assert_eq!(bins, [2., 0., 0., 4., 6., 0., 8., 0.]);
}
