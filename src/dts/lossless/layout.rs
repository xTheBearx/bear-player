//! DTS-HD lossless frame, speaker placement and band coding parameters.
use super::*;

impl Frame {
    pub(super) fn read(b: &mut Bits) -> Option<Self> {
        if b.get(4)? != 0 {
            return None;
        }
        let head = 8 * (b.get(8)? + 1);
        b.intact(32, head)?;
        let bits = b.get(5)? + 1;
        let size = b.get(bits)? + 1;
        let sets = b.get(4)? + 1;
        let segments = b.get(4)?;
        let log = b.get(4)?;
        if size > BUFFER || sets > SETS || !(1..=9).contains(&log) || segments > 10 {
            return None;
        }
        if segments + log > 16 {
            return None;
        }
        let mut frame = Self {
            size,
            sets,
            segments: 1 << segments,
            log,
            unit: 1 << log,
            ..Self::default()
        };
        frame.options(b)?;
        b.seek(head)?;
        Some(frame)
    }

    fn options(&mut self, b: &mut Bits) -> Option<()> {
        self.size_bits = b.get(5)? + 1;
        self.checks = b.get(2)?;
        self.split = b.flag()?;
        self.mask_bits = b.get(5)? + 1;
        if self.split {
            self.low_bits = b.get(4)?;
        }
        Some(())
    }
}
impl Downmix {
    fn read(b: &mut Bits, rows: usize, channels: usize, primary: bool) -> Option<Self> {
        // The highest bit is set for positive values.
        let sign = |code: usize, v: i32| if code >> 8 != 0 { v } else { -v };
        let rows = (0..rows).map(|_| {
            let (mut gain, mut inverse, mut size) = (0, 0, 0);
            if !primary {
                let code = b.get(9)?;
                size = *UNMIX.get((code & 255).checked_sub(41)?)?;
                gain = sign(code, *MIX.get(code & 255)?);
                inverse = sign(code, size)
            }
            let list = (0..channels).map(|_| {
                let code = b.get(9)?;
                let v = *MIX.get(code & 255)?;
                Some(sign(code, if primary { v } else { mul(size, v, 16) }))
            });
            Some((gain, inverse, list.collect::<Option<_>>()?))
        });
        let rows = rows.collect::<Option<_>>()?;
        Some(Self { rows })
    }
}

impl Set {
    pub(super) fn read(b: &mut Bits, f: &Frame, previous: &[Set], placed: bool) -> Option<Self> {
        let start = b.pos;
        let end = start + 8 * (b.get(10)? + 1);
        b.intact(start, end)?;
        let mut s = Self::format(b)?;
        s.below = previous
            .iter()
            .filter(|s| s.layered)
            .map(|s| s.channels)
            .sum();
        s.placement(b, f, previous.is_empty(), placed)?;
        s.read_bands(b, f)?;
        b.seek(end)?;
        Some(s)
    }

    fn format(b: &mut Bits) -> Option<Self> {
        let channels = b.get(4)? + 1;
        if channels > CHANNELS {
            return None;
        }
        let whole = b.get(channels)?;
        let depth = b.get(5)? + 1;
        let storage = b.get(5)? + 1;
        let rate = RATES[b.get(4)?];
        // No interpolation of rates and no alternative sets.
        if !matches!(storage, 16 | 20 | 24) || depth > storage || rate > 192000 || b.get(4)? != 0 {
            return None;
        }
        Some(Self {
            channels,
            whole,
            depth,
            storage,
            rate,
            past: vec![[0; PAST]; channels],
            ..Self::default()
        })
    }
    fn placement(&mut self, b: &mut Bits, f: &Frame, first: bool, placed: bool) -> Option<()> {
        let channels = self.channels;
        if placed {
            self.layout(b, f, first)?;
            if !b.flag()? {
                return None;
            }
            let mask = b.get(f.mask_bits)?;
            self.speakers = (0..32).filter(|i| mask >> i & 1 != 0).collect();
            if self.speakers.len() != channels {
                return None;
            }
        } else {
            // Two channels for a matrix decoder.
            if channels != 2 || f.sets != 1 || b.flag()? {
                return None;
            }
            self.primary = true;
            self.speakers = vec![L, R]
        }
        Some(())
    }
    fn layout(&mut self, b: &mut Bits, f: &Frame, first: bool) -> Option<()> {
        self.primary = b.flag()?;
        if self.primary != first {
            return None;
        }
        let mixed = b.flag()?;
        self.embedded = mixed && b.flag()?;
        let kind = if mixed && first { b.get(3)? } else { 0 };
        self.layered = b.flag()?;
        if !self.layered && f.sets != 1 || kind > 6 {
            return None;
        }
        if mixed {
            let rows = if first {
                [1, 2, 2, 3, 3, 4, 4][kind]
            } else {
                self.below
            };
            self.mix = Downmix::read(b, rows, self.channels, first)?
        }
        Some(())
    }
    fn read_bands(&mut self, b: &mut Bits, f: &Frame) -> Option<()> {
        let rate = self.rate;
        let mut bands = 1;
        if rate > 96000 {
            if b.flag()? {
                return None;
            }
            bands = 2
        }
        self.rate = rate >> (bands - 1);
        self.width = if self.storage > 16 { 5 } else { 4 };
        if f.sets > 1 || bands > 1 {
            self.width = 5
        }
        for i in 0..bands {
            let band = self.band(b, f, i)?;
            self.bands.push(band)
        }
        Some(())
    }
    pub(super) fn band(&self, b: &mut Bits, f: &Frame, index: usize) -> Option<Band> {
        let n = self.channels;
        let mut band = Band::default();
        band.pairing(b, n)?;
        band.predictors(b, n, f.unit)?;
        band.mixed = self.embedded && (index == 0 || b.flag()?);
        let split = if index == 0 { f.split } else { b.flag()? };
        if split {
            band.low_part(b, n, f, index)?;
        }
        let adjusted = if index == 0 { f.split } else { b.flag()? };
        if adjusted {
            for v in &mut band.dropped[..n] {
                *v = b.get(4)?
            }
        }
        Some(band)
    }
}
impl Band {
    fn pairing(&mut self, b: &mut Bits, n: usize) -> Option<()> {
        if b.flag()? && n > 1 {
            let bits = n.next_power_of_two().ilog2() as usize;
            let mut order = [0; CHANNELS];
            let mut factors = [0; CHANNELS / 2];
            for v in &mut order[..n] {
                *v = b.get(bits).filter(|&v| v < n)?
            }
            for v in &mut factors[..n / 2] {
                if b.flag()? {
                    *v = b.folded(7)?
                }
            }
            self.pairs = Some((order, factors))
        }
        Some(())
    }
    fn predictors(&mut self, b: &mut Bits, n: usize, unit: usize) -> Option<()> {
        let mut orders = [0; CHANNELS];
        for v in &mut orders[..n] {
            *v = b.get(4).filter(|&v| v <= unit)?
        }
        for (order, fixed) in orders[..n].iter().zip(&mut self.fixed) {
            if *order == 0 {
                *fixed = b.get(2)?;
            }
        }
        for (&order, adaptive) in orders[..n].iter().zip(&mut self.adaptive) {
            for k in 0..order {
                let v = b.folded(8)?;
                let r = *REFLECTIONS.get(v.unsigned_abs() as usize)?;
                let r = if v < 0 { -r } else { r };
                // From lattice to direct form.
                let old = adaptive.clone();
                for (j, v) in adaptive.iter_mut().enumerate() {
                    *v = v.wrapping_add(mul(r, old[k - 1 - j], 16))
                }
                adaptive.push(r)
            }
        }
        Some(())
    }
    fn low_part(&mut self, b: &mut Bits, n: usize, f: &Frame, index: usize) -> Option<()> {
        self.low_size = b.get(f.size_bits).filter(|&n| n <= f.size)?;
        let checked = f.checks > index.min(1) + 1;
        if self.low_size > 0 && checked {
            self.low_size += 2
        }
        for v in &mut self.low_bits[..n] {
            *v = b.get(4)?;
            if *v > 0 && self.low_size == 0 {
                return None;
            }
        }
        Some(())
    }
}
