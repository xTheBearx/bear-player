//! Read one AC-3 audio block in bitstream order, then synthesize 256 frames.

use super::*;

#[derive(Clone, Copy)]
struct Span {
    start: usize,
    last: usize,
    cutoff: usize,
}

impl Frame {
    pub(super) fn block(
        &mut self,
        b: &mut Bits,
        d: &mut Decoder,
        out: &mut Vec<Mixed>,
    ) -> Option<()> {
        self.switches(b)?;
        self.coupling(b)?;
        let span = self.span();
        self.rematrix_flags(b, span.cutoff)?;
        self.read_exponents(b, span)?;
        self.allocation(b, span)?;
        self.mantissas(b, span.last)?;
        self.rematrix();
        self.e
            .spectral
            .apply(&mut self.ch[1..=self.n], &mut self.seed);
        self.synthesize(d, span.last, out);
        Some(())
    }

    fn switches(&mut self, b: &mut Bits) -> Option<()> {
        let n = self.n;
        for c in &mut self.ch[1..=n] {
            c.short = (!self.e.active || self.e.short) && b.flag()?
        }
        for c in &mut self.ch[1..=n] {
            c.dither = (self.e.active && !self.e.dither) || b.flag()?
        }
        self.dynamic_range(b)?;
        if self.e.active {
            self.e.spectral.read(b, self.e.block == 0, n)?;
        }
        Some(())
    }

    fn dynamic_range(&mut self, b: &mut Bits) -> Option<()> {
        // Dynamic range gain, kept until the frame sends another value.
        for k in 0..if self.mode == 0 { 2 } else { 1 } {
            if b.flag()? {
                let v = b.get(8)? as i32;
                let exponent = ((v >> 5) ^ 4) - 4;
                self.range[k] = (32 + (v & 31)) as f64 / 64. * 2f64.powi(exponent + 1);
            }
        }
        Some(())
    }
    fn span(&self) -> Span {
        let n = self.n;
        let coupled = !self.bands.is_empty();
        let start = usize::from(!coupled);
        let last = n + usize::from(self.lfe);
        let cutoff = if coupled {
            self.ch[0].lo
        } else if self.e.spectral.start != 0 {
            self.e.spectral.start
        } else {
            253
        };
        Span {
            start,
            last,
            cutoff,
        }
    }

    fn rematrix_flags(&mut self, b: &mut Bits, cutoff: usize) -> Option<()> {
        if self.mode == 2 && ((self.e.active && self.e.block == 0) || b.flag()?) {
            self.remat.fill(false);
            for (i, lo) in [13, 25, 37, 61].into_iter().enumerate() {
                if lo < cutoff {
                    self.remat[i] = b.flag()?
                }
            }
        }
        Some(())
    }

    fn read_exponents(&mut self, b: &mut Bits, span: Span) -> Option<()> {
        let Span {
            start,
            last,
            cutoff,
        } = span;
        let n = self.n;
        let mut strategy = [0usize; 7];
        for (offset, value) in strategy[start..=last].iter_mut().enumerate() {
            let j = start + offset;
            *value = if self.e.active {
                self.e.exponents[self.e.block][j]
            } else {
                b.get(if j > n { 1 } else { 2 })?
            };
        }
        self.bandwidth(b, &strategy, cutoff)?;
        for (offset, &code) in strategy[start..=last].iter().enumerate() {
            let j = start + offset;
            self.ch[j].exponents(b, code)?;
            if j > 0 && j <= n && code > 0 {
                b.skip(2)?
            }
        }
        Some(())
    }

    fn bandwidth(&mut self, b: &mut Bits, strategy: &[usize; 7], cutoff: usize) -> Option<()> {
        for (j, &code) in strategy.iter().enumerate().take(self.n + 1).skip(1) {
            if code > 0 {
                let end = if self.join[j - 1] {
                    cutoff
                } else if self.e.spectral.uses(j - 1) {
                    self.e.spectral.start
                } else {
                    73 + 3 * b.get(6)?
                };
                if end > 253 {
                    return None;
                }
                self.ch[j].end = end;
            }
        }
        Some(())
    }

    fn allocation_gains(&mut self, b: &mut Bits, span: Span) -> Option<()> {
        let Span { start, last, .. } = span;
        if (!self.e.active || self.e.allocation) && b.flag()? {
            self.a.info(b)?
        }
        if self.e.active {
            self.enhanced_gains(b, span)?;
        } else if b.flag()? {
            self.a.snr = (b.get(6)? as i32 - 15) * 64;
            for c in &mut self.ch[start..=last] {
                c.fine = b.get(4)? as i32 * 4;
                c.gain = (1 + b.get(3)? as i32) * 128
            }
        }
        Some(())
    }
    fn allocation(&mut self, b: &mut Bits, span: Span) -> Option<()> {
        let Span { start, last, .. } = span;
        self.allocation_gains(b, span)?;
        let coupled = start == 0;
        if coupled && ((self.e.active && !self.e.leak) || b.flag()?) {
            self.e.leak = true;
            self.a.fleak = 768 + b.get(3)? as i32 * 256;
            self.a.sleak = 768 + b.get(3)? as i32 * 256
        }
        self.deltas(b, start)?;
        if (!self.e.active || self.e.skip) && b.flag()? {
            let n = b.get(9)?;
            b.skip(n * 8)?
        }
        for c in &mut self.ch[start..=last] {
            self.a.assign(c)?
        }
        Some(())
    }

    fn enhanced_snr(&mut self, b: &mut Bits, span: Span) -> Option<()> {
        let Span { start, last, .. } = span;
        if self.e.snr != 0 && (self.e.block == 0 || b.flag()?) {
            self.a.snr = (b.get(6)? as i32 - 15) * 64;
            let mut fine = 0;
            for (k, c) in self.ch[start..=last].iter_mut().enumerate() {
                if k == 0 || self.e.snr == 2 {
                    fine = b.get(4)? as i32 * 4
                }
                c.fine = fine;
            }
        }
        Some(())
    }
    fn enhanced_gains(&mut self, b: &mut Bits, span: Span) -> Option<()> {
        let Span { start, last, .. } = span;
        self.enhanced_snr(b, span)?;
        let gains = self.e.gains && b.flag()?;
        for c in &mut self.ch[start..=last] {
            c.gain = if gains {
                (b.get(3)? as i32 + 1) * 128
            } else {
                640
            }
        }
        if self.e.stream_type == 0 && b.flag()? {
            b.skip(10)?
        }
        Some(())
    }

    fn deltas(&mut self, b: &mut Bits, start: usize) -> Option<()> {
        let n = self.n;
        if (!self.e.active || self.e.delta) && b.flag()? {
            let flags = (start..=n).map(|_| b.get(2)).collect::<Option<Vec<_>>>()?;
            for (c, f) in self.ch[start..=n].iter_mut().zip(flags) {
                c.read_delta(b, f)?;
            }
        }
        Some(())
    }

    fn mantissas(&mut self, b: &mut Bits, last: usize) -> Option<()> {
        let n = self.n;
        let mut grouped = Group::default();
        let mut read = false;
        for j in 1..=last {
            grouped.unpack(b, &mut self.ch[j], self.e.block)?;
            self.ch[j].add_dither(&mut self.seed);
            if j <= n && self.join[j - 1] {
                if !read {
                    grouped.unpack(b, &mut self.ch[0], self.e.block)?;
                    read = true
                }
                self.distribute(j)
            }
        }
        Some(())
    }

    fn distribute(&mut self, j: usize) {
        for (k, &lo) in self.bands.iter().enumerate() {
            let hi = self.bands.get(k + 1).copied().unwrap_or(self.ch[0].end);
            for i in lo..hi {
                let shared = if self.ch[0].bap[i] == 0 && self.ch[j].dither {
                    noise(&mut self.seed, self.ch[0].exp[i])
                } else {
                    self.ch[0].coeff[i]
                };
                self.ch[j].coeff[i] = shared * self.coords[j - 1][k]
            }
        }
    }

    fn rematrix(&mut self) {
        for i in 0..4 {
            if self.remat[i] {
                let limits = [13, 25, 37, 61, 253];
                for k in limits[i]..limits[i + 1].min(self.ch[1].end.min(self.ch[2].end)) {
                    let l = self.ch[1].coeff[k];
                    let r = self.ch[2].coeff[k];
                    self.ch[1].coeff[k] = l + r;
                    self.ch[2].coeff[k] = l - r
                }
            }
        }
    }

    fn synthesize(&self, d: &mut Decoder, last: usize, out: &mut Vec<Mixed>) {
        let n = self.n;
        let mut pcm = [[0f32; 10]; 256];
        for j in 1..=last {
            let c = &self.ch[j];
            let y = c.inverse();
            let weights = self.weights[j - 1];
            let gain = -512. * self.range[usize::from(self.mode == 0 && j == 2)];
            for k in 0..256 {
                let v = d.delay[j - 1][k] + y[k] * gain * d.window[k];
                d.delay[j - 1][k] = y[k + 256] * gain * d.window[255 - k];
                let v = if self.e.active && j <= n {
                    d.transients[j - 1].sample(v)
                } else {
                    v
                };
                for (sample, weight) in pcm[k].iter_mut().zip(&weights) {
                    *sample += v as f32 * weight;
                }
            }
        }
        out.extend_from_slice(&pcm);
    }
}

impl Channel {
    fn read_delta(&mut self, b: &mut Bits, f: usize) -> Option<()> {
        if f == 3 {
            return None;
        }
        if f != 0 {
            self.delta.fill(0)
        }
        if f == 1 {
            let mut pos = 0;
            for _ in 0..=b.get(3)? {
                pos += b.get(5)?;
                let len = b.get(4)?;
                let v = b.get(3)? as i32;
                self.delta
                    .get_mut(pos..pos + len)?
                    .fill((v - if v < 4 { 4 } else { 3 }) * 128);
                pos += len
            }
        }
        Some(())
    }

    fn add_dither(&mut self, seed: &mut u32) {
        if !self.dither {
            return;
        }
        for i in 0..self.end {
            if self.bap[i] == 0 {
                self.coeff[i] = noise(seed, self.exp[i]);
            }
        }
    }

    fn inverse(&self) -> Vec<f64> {
        if !self.short {
            return aac::inverse(&self.coeff);
        }
        // Two interleaved sets of 128 coefficients. Shift each half
        // by a quarter of a short window with odd reflection.
        let mut time = Vec::with_capacity(512);
        for side in 0..2 {
            let v: Vec<_> = self.coeff[side..].iter().step_by(2).copied().collect();
            let z = aac::inverse(&v);
            for i in 0..256 {
                let k = i + side * 128;
                time.push(
                    0.5 * if (64..320).contains(&k) {
                        z[k - 64]
                    } else {
                        -z[(k + 192) % 256]
                    },
                );
            }
        }
        time
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reused_delta_survives_and_reserved_or_truncated_values_fail() {
        let mut c = Channel::default();
        c.delta[2] = 77;
        let mut b = Bits::new(&[]);
        c.read_delta(&mut b, 0).unwrap();
        assert_eq!(c.delta[2], 77);
        assert!(c.read_delta(&mut b, 3).is_none());
        assert_eq!(c.delta[2], 77);
        c.read_delta(&mut b, 2).unwrap();
        assert_eq!(c.delta, [0; 50]);
        assert!(c.read_delta(&mut b, 1).is_none());
    }
}
