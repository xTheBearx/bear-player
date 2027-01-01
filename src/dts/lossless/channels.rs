//! Restore and combine lossless channel sets.

use super::*;

impl Set {
    pub(super) fn skip(&mut self, n: usize, core: Option<&Sound>) {
        for band in 0..self.bands.len() {
            // Those of the previous frame are gone.
            self.bands[band].samples = vec![vec![0; n]; self.channels];
            self.silence(band, 0..n);
            self.bands[band].low_bits = [0; CHANNELS];
            self.bands[band].dropped = [0; CHANNELS]
        }
        for (i, &speaker) in self.speakers.iter().enumerate() {
            if core.is_some_and(|c| c.alias(speaker).is_some()) {
                self.whole &= !(1 << i)
            }
        }
        self.embedded &= self.primary;
    }

    pub(super) fn decode_bands(
        &mut self,
        f: &Frame,
        core: Option<&Sound>,
        above: &[Set],
    ) -> Option<()> {
        self.bands[0].predict();
        if self.whole + 1 != 1 << self.channels {
            let above = above.iter().find(|n| self.layered && n.inside());
            self.correct(core?, above, f)?
        }
        if f.split {
            self.bands[0].assemble(f.low_bits)
        }
        for band in self.bands.iter_mut().skip(1) {
            band.predict();
            band.assemble(f.low_bits)
        }
        Some(())
    }

    /// Whether the sets below contain a downmix of this one.
    pub(super) fn inside(&self) -> bool {
        !self.primary && self.embedded && self.layered
    }
    pub(super) fn rescale(&mut self, next: &Set) -> Option<()> {
        for (i, (gain, inverse, list)) in self.mix.rows.iter_mut().enumerate() {
            let (g, v, _) = next.mix.rows.get(i)?;
            *gain = mul(*gain, *g, 15);
            *inverse = mul(*inverse, *v, 16);
            for (k, c) in list.iter_mut().enumerate() {
                let (g, _, _) = next.mix.rows.get(self.below + k)?;
                *c = mul(mul(*c, *v, 16), *g, 15)
            }
        }
        Some(())
    }
    pub(super) fn silence(&mut self, band: usize, range: std::ops::Range<usize>) {
        let first = range.start == 0;
        let band_data = &mut self.bands[band];
        for list in band_data.samples.iter_mut().chain(&mut band_data.low) {
            list[range.clone()].fill(0)
        }
        if band > 0 && first {
            self.past.fill([0; PAST])
        }
    }
    pub(super) fn parameters(&mut self, b: &mut Bits, band: usize, first: bool) -> Option<()> {
        let c = &mut self.coding;
        c.common = b.flag()?;
        let n = if c.common { 1 } else { self.channels };
        for i in 0..n {
            c.rice[i] = b.flag()?;
            c.outliers[i] = 0;
            if !c.common && c.rice[i] && b.flag()? {
                c.outliers[i] = b.get(self.width)? + 1
            }
        }
        let orders = &self.bands[band].adaptive;
        for i in 0..n {
            c.first[i] = (0, 0);
            if first {
                let count = if c.common {
                    orders[..self.channels].iter().map(Vec::len).max()?
                } else {
                    orders[i].len()
                };
                c.first[i] = (count, code_width(b, self.width, c.rice[i])?)
            }
            c.rest[i] = code_width(b, self.width, c.rice[i])?
        }
        Some(())
    }
    pub(super) fn read_segment(&mut self, b: &mut Bits, f: &Frame, span: Segment) -> Option<()> {
        if span.end > b.end {
            return None;
        }
        if self.segment(b, f, &span).is_none() {
            let start = span.index * f.unit;
            self.silence(span.band, start..start + f.unit);
        }
        b.seek(span.end)
    }

    fn segment(&mut self, b: &mut Bits, f: &Frame, span: &Segment) -> Option<()> {
        let (band, segment, end) = (span.band, span.index, span.end);
        if segment == 0 || !b.flag()? {
            self.parameters(b, band, segment == 0)?
        }
        let c = &self.coding;
        let at = segment * f.unit;
        for (i, list) in self.bands[band].samples.iter_mut().enumerate() {
            let k = if c.common { 0 } else { i };
            let (count, bits) = c.first[k];
            let (first, rest) = list.get_mut(at..at + f.unit)?.split_at_mut_checked(count)?;
            residuals(b, c.rice[k], bits, first)?;
            if c.outliers[k] == 0 {
                residuals(b, c.rice[k], c.rest[k], rest)?;
                continue;
            }
            c.read_outliers(b, k, rest, f.log)?;
        }
        if segment == 0 && band == 1 {
            let bits = b.get(5)? + 1;
            for list in &mut self.past {
                for v in &mut list[1..] {
                    *v = b.signed(bits)?
                }
            }
        }
        self.bands[band].read_low(b, at..at + f.unit, end)
    }
}

fn code_width(b: &mut Bits, width: usize, rice: bool) -> Option<usize> {
    // One bit would only hold a zero, so linear codes skip that size.
    let v = b.get(width)?;
    Some(v + usize::from(!rice && v > 0))
}

impl Coding {
    fn read_outliers(&self, b: &mut Bits, k: usize, rest: &mut [i32], log: usize) -> Option<()> {
        // Isolated samples are marked by their place.
        rest.fill(0);
        for _ in 0..b.get(log)? {
            *rest.get_mut(b.get(log)?)? = 1
        }
        for v in rest {
            *v = if *v > 0 {
                b.folded(self.outliers[k])?
            } else {
                b.rice(self.rest[k])?
            }
        }
        Some(())
    }
}
impl Band {
    fn read_low(&mut self, b: &mut Bits, range: std::ops::Range<usize>, end: usize) -> Option<()> {
        if self.low_size > 0 {
            b.seek(end.checked_sub(8 * self.low_size)?)?;
            for (list, &bits) in self.low.iter_mut().zip(&self.low_bits) {
                if bits == 0 {
                    continue;
                }
                for v in &mut list[range.clone()] {
                    *v = b.number(bits)?
                }
            }
        }
        (b.pos <= end).then_some(())
    }
}

impl Set {
    /// Add the output of the core in the resolution of the residual.
    pub(super) fn correct(&mut self, core: &Sound, above: Option<&Set>, f: &Frame) -> Option<()> {
        if core.rate != self.rate {
            return None;
        }
        for i in 0..self.channels {
            if self.whole >> i & 1 != 0 {
                continue;
            }
            self.correct_channel(i, core, above, f)?;
        }
        Some(())
    }

    fn correct_channel(
        &mut self,
        i: usize,
        core: &Sound,
        above: Option<&Set>,
        f: &Frame,
    ) -> Option<()> {
        let from = core.alias(self.speakers[i])?;
        let band = &mut self.bands[0];
        let to = &mut band.samples[i];
        (from.len() == to.len()).then_some(())?;
        let shift = 24 - self.depth + low_width(band.low_bits[i], band.dropped[i], f.low_bits);
        (shift <= 24).then_some(())?;
        let half = (1 << shift) >> 1;
        let to = to.iter_mut().zip(from);
        match above {
            Some(s) => {
                let gain = s.mix.rows.get(self.below + i)?.1;
                for (to, &v) in to {
                    *to = to.wrapping_add(clip(mul(v, gain, 16).wrapping_add(half) >> shift))
                }
            }
            None => {
                for (to, &v) in to {
                    *to = to.wrapping_add((v + half) >> shift)
                }
            }
        }
        Some(())
    }
    /// Take the channels of this set out of those below.
    pub(super) fn separate(&self, below: &mut [Set]) {
        let mut rows = self.mix.rows.iter();
        for s in below.iter_mut().filter(|s| s.layered) {
            for i in 0..s.channels {
                let Some((_, _, row)) = rows.next() else {
                    return;
                };
                self.subtract_row(s, i, row);
            }
        }
    }
    fn subtract_row(&self, s: &mut Set, i: usize, row: &[i32]) {
        for (k, &c) in row.iter().enumerate().filter(|c| *c.1 != 0) {
            let subtract = |to: &mut [i32], from: &[i32]| {
                for (to, &v) in to.iter_mut().zip(from) {
                    *to = to.wrapping_sub(mul(v, c, 15))
                }
            };
            for (a, b) in s.bands.iter_mut().zip(&self.bands).filter(|b| b.1.mixed) {
                subtract(&mut a.samples[i], &b.samples[k])
            }
            if self.bands.get(1).is_some_and(|b| b.mixed) {
                subtract(&mut s.past[i], &self.past[k])
            }
        }
    }
    /// Merge two bands into samples of twice the rate.
    pub(super) fn join(&mut self) -> Vec<Vec<i32>> {
        let (a, b) = self.bands.split_at_mut(1);
        let bands = a[0].samples.iter().zip(&mut b[0].samples);
        bands
            .zip(&self.past)
            .map(|((low, high), past)| {
                let mut low = [&past[..], low].concat();
                merge(&mut low, high);
                let pairs = high.iter().zip(&low[1..]);
                pairs.flat_map(|(&a, &b)| [a, b]).collect()
            })
            .collect()
    }
}
