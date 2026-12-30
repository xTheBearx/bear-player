//! WMA Professional spectrum decoding and gain reconstruction for one block.
use super::{Bits, Coupling, Envelope, Track, aac, coefficient, extension, group, quantizer};

fn group_counts(b: &mut Bits, n: usize, channels: usize) -> Option<(bool, Vec<usize>)> {
    let explicit = b.flag()?;
    let mut counts = vec![n / 4; channels];
    if explicit {
        for count in &mut counts {
            *count = b.get(n.ilog2() as usize - 1)?;
            if *count > n / 4 {
                return None;
            }
        }
    }

    Some((explicit, counts))
}

fn adjustments(b: &mut Bits, channels: usize) -> Option<Vec<i32>> {
    let mut adjust = vec![0i32; channels];
    if channels > 1 {
        let width = b.get(3)?;
        for delta in &mut adjust {
            if b.flag()? {
                *delta = 1 + b.get(width)? as i32;
            }
        }
    }

    Some(adjust)
}

fn read_spectrum(b: &mut Bits, spectrum: &mut [f64], groups: usize, explicit: bool) -> Option<()> {
    let n = spectrum.len();
    let book = 123 + b.get(1)?;
    let mut pos = 0;
    let mut zeros = 0;
    for _ in 0..groups {
        let mut switch = false;
        for mag in group(b)? {
            if mag == 0 {
                zeros += 1;
                switch |= zeros > n / 256;
            } else {
                zeros = 0;
                let value = mag as f64;
                spectrum[pos] = if b.flag()? { -value } else { value };
            }
            pos += 1;
        }
        // In adaptive mode finish the current group, then switch
        // to the run/level tail after a zero run longer than N/256.
        if !explicit && switch {
            break;
        }
    }
    while pos < n {
        let symbol = b.code(book)?;
        if symbol == 0 {
            break;
        }
        let (run, magnitude) = coefficient(b, symbol, n)?;
        pos += run;
        let bin = spectrum.get_mut(pos)?;
        let mag = magnitude as f64;
        *bin = if b.flag()? { -mag } else { mag };
        pos += 1;
    }

    Some(())
}

impl Track {
    fn scales(
        &self,
        b: &mut Bits,
        shift: usize,
        initial: bool,
        history: &mut Option<Envelope>,
    ) -> Option<[i32; 28]> {
        let n = self.n >> shift;
        let edges = &self.edges[shift];
        let bands = edges.len() + 1;
        let update = initial || b.flag()?;
        let mut env = history.unwrap_or(Envelope {
            shift,
            step: 1,
            values: [0; 28],
        });
        if env.shift != shift {
            // Average the first and last included bins. Using the
            // exclusive end shifts some short bands one bin too high.
            let old = env;
            let mut start = 0;
            for (band, end) in edges.iter().copied().chain([n]).enumerate() {
                let middle = (start + end - 1) * (self.n >> old.shift);
                let source = self.edges[old.shift].partition_point(|&edge| 2 * edge * n < middle);
                env.values[band] = old.values[source];
                start = end;
            }
            env.shift = shift;
        }
        if update {
            if history.is_some() {
                env.update(b, bands)?;
            } else {
                env.step = b.get(2)? as i32 + 1;
                let mut level = 0;
                for v in &mut env.values[..bands] {
                    level += b.code(125)? as i32 - 60;
                    *v = level * env.step;
                }
            }
            *history = Some(env);
        }

        Some(env.values)
    }
    fn gains(
        &self,
        b: &mut Bits,
        shift: usize,
        initial: bool,
        members: &[usize],
        history: &mut [Option<Envelope>],
        gains: &mut [[f64; 28]],
    ) -> Option<()> {
        let channels = members.len();
        let bands = self.edges[shift].len() + 1;
        let quant = quantizer(b)?;

        let adjust = adjustments(b, channels)?;
        // The valid bits in the extension control the scale.
        let base_db = 90 * self.depth / 16 + quant;
        let full_scale = (1u64 << (self.depth - 1)) as f64;
        // Both scale envelopes are transmitted even for a silent channel.
        for ch in 0..channels {
            let scales = self.scales(b, shift, initial, &mut history[members[ch]])?;
            // Resampling may discard the peak band even on a reuse block.
            let peak = *scales[..bands].iter().max()?;
            for (gain, scale) in gains[ch].iter_mut().zip(&scales[..bands]) {
                let db = base_db + adjust[ch] + scale - peak;
                *gain = 10f64.powf(db as f64 / 20.) / full_scale;
            }
        }

        Some(())
    }
    pub(super) fn block(
        &self,
        b: &mut Bits,
        shift: usize,
        initial: bool,
        members: &[usize],
        history: &mut [Option<Envelope>],
    ) -> Option<Vec<Vec<f64>>> {
        let n = self.n >> shift;
        let edges = &self.edges[shift];
        let channels = members.len();
        if b.flag()? {
            if !self.low_rate {
                return None;
            }
            // Decode the independently coded base band only. The optional
            // high-frequency and channel reconstruction data remain unused.
            extension(b)?;
            #[cfg(feature = "wma-trace")]
            crate::wma_trace::record("pro-base-only");
        }
        if b.get(if self.channels > 1 { 2 } else { 1 })? != 0 {
            return None;
        }
        let bands = edges.len() + 1;
        let groups = Coupling::read(b, channels, bands, self.channels == 2)?;
        let mut coded = vec![false; channels];
        for flag in &mut coded {
            *flag = b.flag()?
        }
        let mut spectra = vec![vec![0.; n]; channels];
        let mut gains = vec![[0.; 28]; channels];
        if coded.contains(&true) {
            let (explicit, counts) = group_counts(b, n, channels)?;
            self.gains(b, shift, initial, members, history, &mut gains)?;
            for ch in 0..channels {
                if coded[ch] {
                    read_spectrum(b, &mut spectra[ch], counts[ch], explicit)?;
                }
            }
        }
        let mut start = 0;
        for (band, end) in edges.iter().copied().chain([n]).enumerate() {
            for group in &groups {
                group.apply(band, start..end, &mut spectra, &mut gains);
            }
            for ch in 0..channels {
                for bin in &mut spectra[ch][start..end] {
                    *bin *= gains[ch][band];
                }
            }
            start = end;
        }
        Some(spectra.iter().map(|v| aac::inverse(v)).collect())
    }
}
