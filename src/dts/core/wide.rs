//! DTS X96 upper-frequency sets, quantizers and subframe synchronization.
use super::*;
impl Core {
    /// Bands above those of the core from the extension within it.
    pub(super) fn widen(&mut self, b: &mut Bits) -> Option<()> {
        let revision = b.get(4).filter(|v| (1..=8).contains(v))?;
        self.high_channels.clear();
        self.wide(b, revision, None, self.channels.len())?;
        self.active = self.high_channels.len();
        Some(())
    }
    /// The same from the extension substream.
    pub(super) fn widen_sets(&mut self, b: &mut Bits) -> Option<()> {
        let start = b.pos;
        (b.get(32)? == 0x1d95f262).then_some(())?;
        let head = start + 8 * (b.get(6)? + 1);
        b.intact(start + 32, head)?;
        let revision = b.get(4).filter(|v| (1..=8).contains(v))?;
        let checked = b.flag()?;
        let count = b.get(2)? + 1;
        let mut sizes = [0; 4];
        let mut channels = [0; 4];
        for v in &mut sizes[..count] {
            *v = b.get(12)? + 1
        }
        for v in &mut channels[..count] {
            *v = b.get(3)? + 1
        }
        b.seek(head)?;
        self.high_channels.clear();
        for (n, size) in channels.into_iter().zip(sizes).take(count) {
            let end = b.pos + 8 * size;
            if self.high_channels.len() + n > self.channels.len() {
                break;
            }
            self.wide(b, revision, Some(checked), n)?;
            b.seek(end)?
        }
        self.active = self.high_channels.len();
        Some(())
    }
    pub(super) fn wide(
        &mut self,
        b: &mut Bits,
        revision: usize,
        set: Option<bool>,
        n: usize,
    ) -> Option<()> {
        let base = self.high_channels.len();
        let (fine, from) = self.wide_header(b, revision, set, n)?;
        let h = self.header.as_ref()?;
        let mut wide = Wide {
            h,
            base,
            from,
            fine,
            list: &mut self.high_channels,
            field: self.high.get_or_insert_with(|| Field::new(64)),
            seed: &mut self.seed,
        };
        let mut at = 0;
        for &parts in &self.parts[..self.subframes] {
            wide.subframe(b, parts, at)?;
            at += 8 * parts;
        }
        wide.field.settle(wide.list, base, from, h.blocks);
        Some(())
    }
    fn wide_header(
        &mut self,
        b: &mut Bits,
        revision: usize,
        set: Option<bool>,
        n: usize,
    ) -> Option<(bool, usize)> {
        let h = self.header.as_ref()?;
        let base = self.high_channels.len();
        let end = Self::limit(b, set)?;
        let fine = b.flag()?;
        let from = if revision < 8 {
            b.get(5).filter(|&v| v <= 27)?
        } else {
            32
        };
        self.high_channels.resize(base + n, Channel::default());
        Self::high_books(b, &mut self.high_channels[base..], base, fine)?;
        match end {
            Some(end) => b.seek(end)?,
            None if h.crc => b.skip(16)?,
            None => (),
        }
        Some((fine, from))
    }

    fn limit(b: &mut Bits, set: Option<bool>) -> Option<Option<usize>> {
        let start = b.pos;
        let mut end = None;
        if let Some(checked) = set {
            end = Some(start + 8 * (b.get(7)? + 1));
            if checked {
                b.intact(start, end?)?
            }
        }
        Some(end)
    }
    fn high_books(b: &mut Bits, list: &mut [Channel], base: usize, fine: bool) -> Option<()> {
        let n = list.len();
        for ch in list.iter_mut() {
            ch.bands = b.get(6).filter(|&v| v >= 31)? + 1
        }
        for ch in list.iter_mut() {
            let mut v = b.get(3)?;
            if v > 0 && base > 0 {
                v += base - 1
            }
            ch.source = Some(v).filter(|&v| v <= base + n)?
        }
        for ch in list.iter_mut() {
            ch.scale_book = b.get(3).filter(|&v| v < 6)?
        }
        for ch in list.iter_mut() {
            ch.allocation_book = b.get(3)?
        }
        for k in 0..if fine { 10 } else { 6 } {
            for ch in list.iter_mut() {
                ch.books[k] = b.get(width(k))?
            }
        }
        Some(())
    }
}

struct Wide<'a> {
    h: &'a Header,
    base: usize,
    from: usize,
    fine: bool,
    list: &'a mut [Channel],
    field: &'a mut Field,
    seed: &'a mut u32,
}
impl Channel {
    fn wide_quantizers(&mut self, b: &mut Bits, from: usize, fine: bool) -> Option<()> {
        let mut v = 0;
        for k in from..self.bands {
            if self.allocation_book < 7 {
                let size = if fine { 7 } else { 5 };
                v += b.prefix(bits::samples(size, self.allocation_book))?
            } else {
                v = b.number(if fine { 4 } else { 3 })?
            }
            let most = if fine { 15 } else { 7 };
            self.quantizers[k] = u8::try_from(v).ok().filter(|&v| v <= most)?
        }
        Some(())
    }
}

impl Wide<'_> {
    fn subframe(&mut self, b: &mut Bits, parts: usize, at: usize) -> Option<()> {
        let (base, from) = (self.base, self.from);
        let n = parts * 8;
        self.parameters(b)?;
        self.shapes(b, at, n)?;
        for p in 0..parts {
            self.samples(b, at + p * 8)?;
            if (self.h.checks || p + 1 == parts) && b.get(16)? != 0xffff {
                return None;
            }
        }
        self.field.finish(self.list, base, from, at..at + n);
        Some(())
    }
    fn parameters(&mut self, b: &mut Bits) -> Option<()> {
        let (base, from, fine) = (self.base, self.from, self.fine);
        let list = &mut *self.list;
        predictors(b, &mut list[base..], from)?;
        for ch in &mut list[base..] {
            ch.wide_quantizers(b, from, fine)?;
        }
        for ch in &mut list[base..] {
            let mut index = 0;
            for k in from..ch.bands {
                ch.scales[k][0] = scale(b, ch.scale_book, &mut index)?
            }
        }
        ratios(b, list, base)?;
        if self.h.crc {
            b.skip(16)?
        }
        Some(())
    }
    fn shapes(&mut self, b: &mut Bits, at: usize, n: usize) -> Option<()> {
        let (base, from) = (self.base, self.from);
        for (c, ch) in self.list.iter().enumerate().skip(base) {
            for k in from..ch.bands {
                let out = &mut self.field.band(c, k)[PAST + at..][..n];
                let scale = ch.scales[k][0];
                match ch.quantizers[k] {
                    0 if scale > 1 => Self::noise(self.seed, out, scale),
                    0 => out.fill(0),
                    1 => Self::read_shapes(b, scale, out)?,
                    _ => (),
                }
            }
        }
        Some(())
    }
    fn read_shapes(b: &mut Bits, scale: i32, out: &mut [i32]) -> Option<()> {
        for chunk in out.chunks_mut(16) {
            shape(b, scale, chunk)?
        }
        Some(())
    }

    fn noise(seed: &mut u32, out: &mut [i32], scale: i32) {
        // Noise in place of an empty band.
        for v in out {
            *seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            let noise = (*seed & 0x7fffffff) as i32 - 0x40000000;
            *v = mul(noise, scale, 31)
        }
    }
    fn samples(&mut self, b: &mut Bits, at: usize) -> Option<()> {
        let (base, from) = (self.base, self.from);
        let steps = if self.h.lossless {
            &FINE_STEPS
        } else {
            &LOSSY_STEPS
        };
        let mut x = [0; 8];
        for (c, ch) in self.list.iter().enumerate().skip(base) {
            for k in from..ch.bands {
                let q = ch.quantizers[k] as usize;
                if q > 1 {
                    samples(b, q - 1, &ch.books, &mut x)?;
                    let out = &mut self.field.band(c, k)[PAST + at..][..8];
                    restore::<false>(&x, steps[q - 1], ch.scales[k][0], out)
                }
            }
        }

        Some(())
    }
}
