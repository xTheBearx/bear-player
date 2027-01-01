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

fn signed(b: &mut Bits, magnitude: usize) -> Option<f64> {
    let value = magnitude as f64;
    Some(if b.flag()? { -value } else { value })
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
                spectrum[pos] = signed(b, mag)?;
            }
            pos += 1;
        }
        // In adaptive mode finish the current group, then switch
        // to the run/level tail after a zero run longer than N/256.
        if !explicit && switch {
            break;
        }
    }
    read_tail(b, spectrum, pos, book)
}

fn read_tail(b: &mut Bits, spectrum: &mut [f64], mut pos: usize, book: usize) -> Option<()> {
    let n = spectrum.len();
    while pos < n {
        let symbol = b.code(book)?;
        if symbol == 0 {
            break;
        }
        let (run, magnitude) = coefficient(b, symbol, n)?;
        pos += run;
        let bin = spectrum.get_mut(pos)?;
        *bin = signed(b, magnitude)?;
        pos += 1;
    }

    Some(())
}

/// Channels sharing a transform header at this position in the frame.
pub(super) struct Block<'a> {
    pub(super) shift: usize,
    pub(super) initial: bool,
    pub(super) members: &'a [usize],
}

impl Envelope {
    fn initial(&mut self, b: &mut Bits, bands: usize) -> Option<()> {
        self.step = b.get(2)? as i32 + 1;
        let mut level = 0;
        for v in &mut self.values[..bands] {
            level += b.code(125)? as i32 - 60;
            *v = level * self.step;
        }
        Some(())
    }
}

impl Track {
    fn resample(&self, env: &mut Envelope, shift: usize) {
        let n = self.n >> shift;
        let edges = &self.edges[shift];
        // Average the first and last included bins. Using the
        // exclusive end shifts some short bands one bin too high.
        let old = *env;
        let mut start = 0;
        for (band, end) in edges.iter().copied().chain([n]).enumerate() {
            let middle = (start + end - 1) * (self.n >> old.shift);
            let source = self.edges[old.shift].partition_point(|&edge| 2 * edge * n < middle);
            env.values[band] = old.values[source];
            start = end;
        }
        env.shift = shift;
    }

    fn scales(
        &self,
        b: &mut Bits,
        shift: usize,
        initial: bool,
        history: &mut Option<Envelope>,
    ) -> Option<[i32; 28]> {
        let bands = self.edges[shift].len() + 1;
        let update = initial || b.flag()?;
        let mut env = history.unwrap_or(Envelope {
            shift,
            step: 1,
            values: [0; 28],
        });
        if env.shift != shift {
            self.resample(&mut env, shift);
        }
        if update {
            if history.is_some() {
                env.update(b, bands)?;
            } else {
                env.initial(b, bands)?;
            }
            *history = Some(env);
        }

        Some(env.values)
    }
    fn gains(
        &self,
        b: &mut Bits,
        block: &Block,
        history: &mut [Option<Envelope>],
        gains: &mut [[f64; 28]],
    ) -> Option<()> {
        let channels = block.members.len();
        let bands = self.edges[block.shift].len() + 1;
        let quant = quantizer(b)?;

        let adjust = adjustments(b, channels)?;
        // The valid bits in the extension control the scale.
        let base_db = 90 * self.depth / 16 + quant;
        let full_scale = (1u64 << (self.depth - 1)) as f64;
        // Both scale envelopes are transmitted even for a silent channel.
        for (ch, &member) in block.members.iter().enumerate() {
            let scales = self.scales(b, block.shift, block.initial, &mut history[member])?;
            // Resampling may discard the peak band even on a reuse block.
            let peak = *scales[..bands].iter().max()?;
            for (gain, scale) in gains[ch].iter_mut().zip(&scales[..bands]) {
                let db = base_db + adjust[ch] + scale - peak;
                *gain = 10f64.powf(db as f64 / 20.) / full_scale;
            }
        }

        Some(())
    }
    fn block_header(&self, b: &mut Bits) -> Option<()> {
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
        Some(())
    }

    pub(super) fn block(
        &self,
        b: &mut Bits,
        block: &Block,
        history: &mut [Option<Envelope>],
    ) -> Option<Vec<Vec<f64>>> {
        let n = self.n >> block.shift;
        let edges = &self.edges[block.shift];
        let channels = block.members.len();
        self.block_header(b)?;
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
            self.gains(b, block, history, &mut gains)?;
            for ch in 0..channels {
                if coded[ch] {
                    read_spectrum(b, &mut spectra[ch], counts[ch], explicit)?;
                }
            }
        }
        self.apply_gains(block.shift, &groups, &mut spectra, &mut gains);
        Some(spectra.iter().map(|v| aac::inverse(v)).collect())
    }

    fn apply_gains(
        &self,
        shift: usize,
        groups: &[Coupling],
        spectra: &mut [Vec<f64>],
        gains: &mut [[f64; 28]],
    ) {
        let edges = &self.edges[shift];
        let n = self.n >> shift;
        let channels = spectra.len();
        let mut start = 0;
        for (band, end) in edges.iter().copied().chain([n]).enumerate() {
            for group in groups {
                group.apply(band, start..end, spectra, gains);
            }
            for ch in 0..channels {
                for bin in &mut spectra[ch][start..end] {
                    *bin *= gains[ch][band];
                }
            }
            start = end;
        }
    }
}
