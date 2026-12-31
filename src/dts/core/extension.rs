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
        let good = match more {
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
        };
        if !good {
            self.channels.truncate(self.own);
            self.more = None;
            self.rear = false
        }
        if let Some(b) = bits {
            self.xbr = self.refine(&mut Bits::new(b)).is_some()
        }
        let Some(bands) = bands else {
            return;
        };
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
        b.seek(head)?;
        self.more = Some(More {
            width,
            core,
            gain: checked as i32,
            ..More::default()
        });
        self.frame(b, Part::More)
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
        let mut sets: Vec<Vec<usize>> = vec![];
        for _ in 0..count {
            let n = b.get(3)? + 1;
            let width = b.get(2)? + 5;
            let bands = (0..n).map(|_| b.get(width).map(|v| v + 1).filter(|&v| v <= BANDS));
            sets.push(bands.collect::<Option<_>>()?)
        }
        b.seek(head)?;
        let mut base = 0;
        for (set, size) in sets.iter().zip(sizes) {
            let end = b.pos + 8 * size;
            if base + set.len() <= self.channels.len() {
                let mut at = 0;
                for i in 0..self.subframes {
                    self.residual(b, i, base, set, split, &mut at)?
                }
            }
            base += set.len();
            b.seek(end)?
        }
        Some(())
    }
    fn residual(
        &mut self,
        b: &mut Bits,
        i: usize,
        base: usize,
        set: &[usize],
        split: bool,
        at: &mut usize,
    ) -> Option<()> {
        let h = self.header.as_ref()?;
        let mut widths = [0; 8];
        let mut quantizers = [[0; BANDS]; 8];
        let mut scales = [[[0; 2]; BANDS]; 8];
        for w in &mut widths[..set.len()] {
            *w = b.get(2)? + 2
        }
        for (k, &n) in set.iter().enumerate() {
            for q in &mut quantizers[k][..n] {
                *q = b.get(widths[k]).filter(|&v| v <= 26)?
            }
        }
        for w in &mut widths[..set.len()] {
            *w = b.get(3).filter(|&v| v > 0)?
        }
        let change = |c: usize, k: usize| match split {
            true => self.transients[i][base + c][k] as usize,
            false => 0,
        };
        for (c, &n) in set.iter().enumerate() {
            let table: &[i32] = if self.channels[base + c].scale_book > 5 {
                &FINE_SCALES
            } else {
                &SCALES
            };
            for k in (0..n).filter(|&k| quantizers[c][k] > 0) {
                let first = *table.get(b.get(widths[c])?)?;
                let second = match change(c, k) {
                    0 => first,
                    _ => *table.get(b.get(widths[c])?)?,
                };
                scales[c][k] = [first, second]
            }
        }
        let mut x = [0; 8];
        for p in 0..self.parts[i] {
            for (c, &n) in set.iter().enumerate() {
                for k in 0..n {
                    let q = quantizers[c][k];
                    if q == 0 {
                        continue;
                    }
                    // No prefix codes here.
                    samples(b, q, &[usize::MAX; 10], &mut x)?;
                    let change = change(c, k);
                    let scale = scales[c][k][usize::from(change > 0 && p >= change)];
                    let out = &mut self.field.band(base + c, k)[PAST + *at + p * 8..][..8];
                    restore(&x, FINE_STEPS[q], scale, true, out)
                }
            }
            if (h.checks || p + 1 == self.parts[i]) && b.get(16)? != 0xffff {
                return None;
            }
        }
        *at += self.parts[i] * 8;
        Some(())
    }
}
