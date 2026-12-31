//! Read each channel set and its subframes in the transmitted order.
use super::*;
/// Separate sample cursors for full-rate and low-frequency channels.
struct Position {
    base: usize,
    part: Part,
    at: usize,
    low: usize,
}

impl Core {
    fn extent(&mut self, b: &mut Bits, part: Part) -> Option<(usize, Option<usize>)> {
        let h = self.header.as_ref()?;
        let base = self.channels.len();
        let start = b.pos;
        let mut end = None;
        let count = match part {
            Part::Core => {
                self.subframes = b.get(4)? + 1;
                let n = b.get(3)? + 1;
                (n == LAYOUTS[h.mode].len()).then_some(n)?
            }
            Part::Rear => 1,
            Part::More => {
                let more = self.more.as_mut()?;
                end = Some(start + 8 * (b.get(7)? + 1));
                // The caller has put the flag for checks in place of a gain.
                if more.gain != 0 {
                    b.intact(start, end?)?
                }
                let n = b.get(3)? + 1;
                if base + n > CHANNELS {
                    return None;
                }
                more.read(b, n)?;
                n
            }
        };
        Some((count, end))
    }
    pub(super) fn set(&mut self, b: &mut Bits, part: Part) -> Option<usize> {
        let (count, end) = self.extent(b, part)?;
        let base = self.channels.len();
        self.channels.resize(base + count, Channel::default());
        let list = &mut self.channels[base..];
        for ch in list.iter_mut() {
            ch.bands = b.get(5).filter(|&v| v <= 30)? + 2
        }
        for ch in list.iter_mut() {
            ch.shapes = b.get(5)? + 1
        }
        for ch in list.iter_mut() {
            let mut n = b.get(3)?;
            // Extension sets count from the last channel before them.
            if n > 0 && part == Part::More {
                n += base - 1
            }
            ch.source = Some(n).filter(|&n| n <= base + count)?
        }
        Self::books(b, list)?;
        match end {
            Some(end) => b.seek(end)?,
            None if self.header.as_ref()?.crc => b.skip(16)?,
            None => (),
        }
        Some(base)
    }
    fn books(b: &mut Bits, list: &mut [Channel]) -> Option<()> {
        for ch in list.iter_mut() {
            ch.transients = b.get(2)?
        }
        for ch in list.iter_mut() {
            ch.scale_book = b.get(3).filter(|&v| v < 7)?
        }
        for ch in list.iter_mut() {
            ch.allocation_book = b.get(3).filter(|&v| v < 7)?
        }
        for k in 0..10 {
            for ch in list.iter_mut() {
                ch.books[k] = b.get(width(k))?
            }
        }
        for k in 0..10 {
            for ch in list.iter_mut().filter(|c| c.books[k] < SELECTIONS[k]) {
                ch.adjust[k] = ADJUST[b.get(2)?]
            }
        }
        Some(())
    }
    /// All subframes of a set of channels.
    pub(super) fn frame(&mut self, b: &mut Bits, part: Part) -> Option<()> {
        let base = self.set(b, part)?;
        let mut cursor = Position {
            base,
            part,
            at: 0,
            low: 8,
        };
        for i in 0..self.subframes {
            self.side(b, i, base, part)?;
            self.audio(b, i, &mut cursor)?
        }
        let blocks = self.header.as_ref()?.blocks;
        self.field.settle(&self.channels, base, 0, blocks);
        Some(())
    }
    /// Parameters of a subframe.
    fn side(&mut self, b: &mut Bits, i: usize, base: usize, part: Part) -> Option<()> {
        let h = self.header.as_ref()?;
        if part == Part::Core {
            self.parts[i] = b.get(2)? + 1;
            b.skip(3)?
        }
        let list = &mut self.channels;
        predictors(b, &mut list[base..], 0)?;
        for ch in &mut list[base..] {
            ch.allocations(b)?;
        }
        for (n, ch) in list.iter().enumerate().skip(base) {
            ch.read_transients(b, self.parts[i], &mut self.transients[i][n])?;
        }
        for (n, ch) in list.iter_mut().enumerate().skip(base) {
            ch.read_scales(b, &self.transients[i][n])?;
        }
        ratios(b, list, base)?;
        if h.drc && part == Part::Core {
            b.skip(8)?
        }
        if h.crc {
            b.skip(16)?
        }
        Some(())
    }
    fn audio(&mut self, b: &mut Bits, i: usize, cursor: &mut Position) -> Option<()> {
        let h = self.header.as_ref()?;
        let parts = self.parts[i];
        let n = parts * 8;
        let at = cursor.at;
        if at + n > h.blocks {
            return None;
        }
        let low = h.low;
        self.read_shapes(b, cursor, n)?;
        if low > 0 && cursor.part == Part::Core {
            self.read_low(b, &mut cursor.low, 2 * low * parts)?;
        }
        let checks = self.header.as_ref()?.checks;
        for p in 0..parts {
            self.read_samples(b, i, p, cursor)?;
            if (checks || p + 1 == parts) && b.get(16)? != 0xffff {
                return None;
            }
        }
        self.field
            .finish(&self.channels, cursor.base, 0, at..at + n);
        cursor.at += n;
        Some(())
    }

    fn read_shapes(&mut self, b: &mut Bits, cursor: &Position, n: usize) -> Option<()> {
        let list = &self.channels;
        for (c, ch) in list.iter().enumerate().skip(cursor.base) {
            for (k, row) in ch.scales.iter().enumerate().take(ch.bands).skip(ch.shapes) {
                let out = &mut self.field.band(c, k)[PAST + cursor.at..][..n];
                shape(b, row[0], out)?
            }
        }
        Some(())
    }

    fn read_low(&mut self, b: &mut Bits, low: &mut usize, n: usize) -> Option<()> {
        let out = self.low.get_mut(*low..*low + n)?;
        for v in &mut *out {
            *v = b.signed(8)?
        }
        let scale = mul(4697620, *FINE_SCALES.get(b.get(8)?)?, 23);
        for v in out {
            *v = clip((*v * scale) >> 4)
        }
        *low += n;
        Some(())
    }

    fn read_samples(&mut self, b: &mut Bits, i: usize, p: usize, cursor: &Position) -> Option<()> {
        let h = self.header.as_ref()?;
        let steps = if h.lossless {
            &FINE_STEPS
        } else {
            &LOSSY_STEPS
        };
        let from = PAST + cursor.at + p * 8;
        let mut x = [0; 8];
        let field = &mut self.field;
        for (c, ch) in self.channels.iter().enumerate().skip(cursor.base) {
            let changes = &self.transients[i][c];
            for (k, &change) in changes.iter().enumerate().take(ch.shapes) {
                let q = ch.quantizers[k] as usize;
                let out = &mut field.band(c, k)[from..from + 8];
                if q == 0 {
                    out.fill(0);
                    continue;
                }
                let coded = samples(b, q, &ch.books, &mut x)?;
                let change = change as usize;
                let mut scale = ch.scales[k][usize::from(change > 0 && p >= change)];
                if coded {
                    scale = clip(((ch.adjust[q - 1] * scale as i64) >> 22) as i32)
                }
                restore::<false>(&x, steps[q], scale, out)
            }
        }
        Some(())
    }
}

impl Channel {
    fn allocations(&mut self, b: &mut Bits) -> Option<()> {
        for k in 0..self.shapes {
            let v = if self.allocation_book < 5 {
                b.prefix(bits::allocations(self.allocation_book))?
            } else {
                b.number(self.allocation_book - 1)?
            };
            self.quantizers[k] = u8::try_from(v).ok().filter(|&v| v <= 26)?
        }
        Some(())
    }

    fn read_transients(&self, b: &mut Bits, parts: usize, list: &mut [u8; BANDS]) -> Option<()> {
        list.fill(0);
        if parts > 1 {
            for k in (0..self.shapes).filter(|&k| self.quantizers[k] > 0) {
                list[k] = b.prefix(bits::transients(self.transients))? as u8
            }
        }
        Some(())
    }

    fn read_scales(&mut self, b: &mut Bits, changes: &[u8; BANDS]) -> Option<()> {
        let mut index = 0;
        for (k, &change) in changes.iter().enumerate().take(self.shapes.max(self.bands)) {
            let quiet = k < self.shapes && self.quantizers[k] == 0;
            self.scales[k] = if quiet {
                [0; 2]
            } else {
                let first = scale(b, self.scale_book, &mut index)?;
                let split = k < self.shapes && change > 0;
                let second = if split {
                    scale(b, self.scale_book, &mut index)?
                } else {
                    first
                };
                [first, second]
            }
        }
        Some(())
    }
}
