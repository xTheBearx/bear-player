//! Add rear and extension speakers or residual sample precision to a core.
use super::*;
impl Core {
    /// Decode the extensions that are within the core or were found next to
    /// it. A damaged one leaves the core as it was.
    pub fn extend(
        &mut self,
        data: &[u8],
        more: Option<&[u8]>,
        bits: Option<&[u8]>,
        bands: Option<Option<&[u8]>>,
    ) {
        let (kind, at) = self.found.unwrap_or((usize::MAX, 0));
        let size = self.header.as_ref().map_or(0, |h| h.size);
        let own = &data[..data.len().min(size)];
        let good = self.extend_channels(more, own, kind, at);
        if !good {
            self.channels.truncate(self.own);
            self.more = None;
            self.rear = false
        }
        if let Some(b) = bits {
            self.xbr = self.refine(&mut Bits::new(b)).is_some()
        }
        if let Some(bands) = bands {
            self.extend_bands(bands, own, kind, at);
        }
    }

    fn extend_channels(&mut self, more: Option<&[u8]>, own: &[u8], kind: usize, at: usize) -> bool {
        match more {
            Some(b) => self.more(&mut Bits::new(b)).is_some(),
            None if kind == 6 => {
                let mut b = Bits::new(own);
                b.seek(at).and_then(|_| self.more(&mut b)).is_some()
            }
            None if kind == 0 => {
                let mut b = Bits::new(own);
                self.rear = self
                    .header
                    .as_ref()
                    .is_some_and(|h| h.mask() >> CS & 1 == 0);
                self.rear
                    && b.seek(at)
                        .and_then(|_| self.frame(&mut b, Part::Rear))
                        .is_some()
            }
            None => true,
        }
    }

    fn extend_bands(&mut self, bands: Option<&[u8]>, own: &[u8], kind: usize, at: usize) {
        let good = match bands {
            Some(b) => self.widen_sets(&mut Bits::new(b)),
            None if kind == 2 => {
                let mut b = Bits::new(own);
                b.seek(at).and_then(|_| self.widen(&mut b))
            }
            None => return,
        };
        if good.is_none() {
            self.active = 0;
            self.high = None
        }
    }
    fn more(&mut self, b: &mut Bits) -> Option<()> {
        let start = b.pos;
        if b.get(32)? != 0x47004a03 {
            return None;
        }
        let head = start + 8 * (b.get(6)? + 1);
        b.intact(start + 32, head)?;
        let checked = b.flag()?;
        let width = b.get(5)? + 1;
        if width <= CS as usize || b.get(2)? != 0 {
            return None;
        }
        b.skip(14)?;
        let core = b.get(width)? as u32;
        self.check_mask(core)?;
        b.seek(head)?;
        self.more = Some(More {
            width,
            core,
            gain: checked as i32,
            ..More::default()
        });
        self.frame(b, Part::More)
    }
    fn check_mask(&self, core: u32) -> Option<()> {
        // Side channels of the core may have moved.
        let mut mask = self.header.as_ref()?.mask();
        for (from, to) in [(LS, LSS), (RS, RSS)] {
            if mask >> from & 1 != 0 && core >> to & 1 != 0 {
                mask ^= 1 << from | 1 << to
            }
        }
        if core != mask {
            return None;
        }
        Some(())
    }

    /// Residual samples of more channels at a higher bit rate.
    fn refine(&mut self, b: &mut Bits) -> Option<()> {
        let start = b.pos;
        if b.get(32)? != 0x655e315e {
            return None;
        }
        let head = start + 8 * (b.get(6)? + 1);
        b.intact(start + 32, head)?;
        let count = b.get(2)? + 1;
        let mut sizes = [0; 4];
        for v in &mut sizes[..count] {
            *v = b.get(14)? + 1
        }
        let split = b.flag()?;
        let sets = Self::residual_bands(b, count)?;
        b.seek(head)?;
        let mut base = 0;
        for (bands, size) in sets.iter().zip(sizes) {
            let end = b.pos + 8 * size;
            if base + bands.len() <= self.channels.len() {
                let set = ResidualSet { base, bands, split };
                let mut at = 0;
                for i in 0..self.subframes {
                    self.residual(b, i, &set, &mut at)?
                }
            }
            base += bands.len();
            b.seek(end)?
        }
        Some(())
    }
    fn residual_bands(b: &mut Bits, count: usize) -> Option<Vec<Vec<usize>>> {
        let mut sets: Vec<Vec<usize>> = vec![];
        for _ in 0..count {
            let n = b.get(3)? + 1;
            let width = b.get(2)? + 5;
            let bands = (0..n).map(|_| b.get(width).map(|v| v + 1).filter(|&v| v <= BANDS));
            sets.push(bands.collect::<Option<_>>()?)
        }
        Some(sets)
    }

    fn residual(
        &mut self,
        b: &mut Bits,
        i: usize,
        set: &ResidualSet,
        at: &mut usize,
    ) -> Option<()> {
        let h = self.header.as_ref()?;
        let changes = &self.transients[i][set.base..];
        let residual = set.parameters(b, &self.channels[set.base..], changes)?;
        for p in 0..self.parts[i] {
            residual.add(b, &mut self.field, *at, p)?;
            if (h.checks || p + 1 == self.parts[i]) && b.get(16)? != 0xffff {
                return None;
            }
        }
        *at += self.parts[i] * 8;
        Some(())
    }
}

struct ResidualSet<'a> {
    base: usize,
    bands: &'a [usize],
    split: bool,
}

#[derive(Default)]
struct Residual {
    base: usize,
    quantizers: [[usize; BANDS]; CHANNELS],
    scales: [[[i32; 2]; BANDS]; CHANNELS],
    changes: [[u8; BANDS]; CHANNELS],
}

impl ResidualSet<'_> {
    fn parameters(
        &self,
        b: &mut Bits,
        channels: &[Channel],
        changes: &[[u8; BANDS]],
    ) -> Option<Residual> {
        let mut result = Residual {
            base: self.base,
            ..Residual::default()
        };
        let mut widths = [0; CHANNELS];
        for w in &mut widths[..self.bands.len()] {
            *w = b.get(2)? + 2
        }
        for (k, &n) in self.bands.iter().enumerate() {
            for q in &mut result.quantizers[k][..n] {
                *q = b.get(widths[k]).filter(|&v| v <= 26)?
            }
        }
        for w in &mut widths[..self.bands.len()] {
            *w = b.get(3).filter(|&v| v > 0)?
        }
        if self.split {
            let n = self.bands.len();
            result.changes[..n].copy_from_slice(&changes[..n]);
        }
        result.read_scales(b, &widths, channels, self.bands)?;
        Some(result)
    }
}

impl Residual {
    fn read_scales(
        &mut self,
        b: &mut Bits,
        widths: &[usize],
        channels: &[Channel],
        bands: &[usize],
    ) -> Option<()> {
        for (c, &n) in bands.iter().enumerate() {
            let table: &[i32] = if channels[c].scale_book > 5 {
                &FINE_SCALES
            } else {
                &SCALES
            };
            let quantizers = &self.quantizers[c];
            for k in (0..n).filter(|&k| quantizers[k] > 0) {
                let first = *table.get(b.get(widths[c])?)?;
                let second = match self.changes[c][k] {
                    0 => first,
                    _ => *table.get(b.get(widths[c])?)?,
                };
                self.scales[c][k] = [first, second]
            }
        }
        Some(())
    }

    fn add(&self, b: &mut Bits, field: &mut Field, at: usize, p: usize) -> Option<()> {
        let mut x = [0; 8];
        for (c, row) in self.quantizers.iter().enumerate() {
            for (k, &q) in row.iter().enumerate() {
                if q == 0 {
                    continue;
                }
                // No prefix codes here.
                samples(b, q, &[usize::MAX; 10], &mut x)?;
                let change = self.changes[c][k] as usize;
                let scale = self.scales[c][k][usize::from(change > 0 && p >= change)];
                let out = &mut field.band(self.base + c, k)[PAST + at + p * 8..][..8];
                restore::<true>(&x, FINE_STEPS[q], scale, out)
            }
        }
        Some(())
    }
}
