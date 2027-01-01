//! WMA Professional and Lossless frame indexing across packet boundaries.
use super::{Bits, MAX_GROUP_BITS, Prefix, Read, Seek, SeekFrom, Track};

#[derive(Default)]
struct Continuation {
    pending: Option<(usize, usize, bool)>,
    prefix_bits: Prefix,
}

fn next_has_tail(r: &mut (impl Read + Seek), width: usize) -> Option<bool> {
    let mut header = [0; 4];
    r.read_exact(&mut header).ok()?;
    r.seek(SeekFrom::Current(-4)).ok()?;
    let mut next = Bits::new(&header);
    next.skip(6)?;

    Some(next.get(width)? != 0)
}

fn zero_fill(bits: &mut Bits) -> Option<()> {
    while bits.pos < bits.end {
        if bits.get((bits.end - bits.pos).min(32))? != 0 {
            return None;
        }
    }

    Some(())
}

impl Track {
    fn read_header(&self, mut bits: Bits) -> Option<(bool, usize)> {
        let Self {
            lossless,
            n,
            channels,
            drc,
            ..
        } = *self;
        let max_shift = self.window.len() - 1;
        if lossless {
            return crate::wmalossless::header(&mut bits, n, max_shift, channels);
        }
        if max_shift != 0 {
            self.layout(&mut bits, |_, _, _| {})?;
        }
        Some((false, Self::trim(&mut bits, channels, n, drc)?.len()))
    }
    fn record(&mut self, index: usize, (reset, kept): (bool, usize)) -> Option<()> {
        let Self { lossless, n, .. } = *self;
        if reset && kept != 0 {
            self.resets.push(index);
        }
        // Pro's first coded frame only primes the overlap. The
        // second coded frame owns output frame zero and its trims.
        if !lossless && index == 0 {
            return Some(());
        }
        let index = index - usize::from(!lossless);
        if kept < n {
            let removed = self.removed().checked_add(n - kept)?;
            self.trims.push((index, removed));
        }
        Some(())
    }
    fn removed(&self) -> usize {
        self.trims.last().map_or(0, |&(_, removed)| removed)
    }

    fn unprefixed_index(&mut self, r: &mut (impl Read + Seek), base: u64) -> Option<()> {
        let mut data = vec![0; self.stride];
        let mut packet = 0;
        let mut state = Default::default();
        let mut pcm = vec![[0.; 10]; self.n];
        while packet < self.packets {
            let (next, mut bits) = self.packet_group(r, base, packet, &mut data)?;
            loop {
                crate::index::active()?;
                if self.starts.len() >= 4_000_000 || bits.pos >= self.stride * 8 {
                    return None;
                }
                let offset = bits.pos as u32;
                pcm.fill([0.; 10]);
                let info = self
                    .lossless_format()
                    .payload(&mut state, &mut bits, &mut pcm, true)?;
                self.record(self.starts.len(), info)?;
                self.starts.push((packet, offset));
                if !bits.flag()? {
                    break;
                }
            }
            packet = next;
        }

        Some(())
    }

    fn continuation(
        &mut self,
        r: &mut (impl Read + Seek),
        bits: &mut Bits,
        carry: &Carry,
        state: &mut Continuation,
    ) -> Option<()> {
        let Some((available, prefix, padding)) = state.pending.take() else {
            return (carry.count == 0).then_some(());
        };
        if padding && carry.count == 0 {
            // A zero suffix was fill. No trim has been recorded for it.
            self.starts.pop()?;
            return Some(());
        }
        let span = carry.complete(bits, available, prefix)?;
        if span.total + self.starts.last()?.1 as usize > MAX_GROUP_BITS {
            return None;
        }
        let extend = carry.extended(r, self, &span)?;
        self.extended_final |= extend;
        state.prefix_bits.append(bits.clone(), span.payload)?;
        if span.total >= span.length && !extend {
            let info = self.read_header(state.prefix_bits.bits())?;
            self.record(self.starts.len() - 1, info)?;
            bits.skip(span.payload)
        } else {
            state.continue_frame(carry, span, self.lossless)
        }
    }

    fn frame_starts(
        &mut self,
        mut bits: Bits,
        packet: u32,
        mut after_carry: bool,
        state: &mut Continuation,
    ) -> Option<()> {
        let width = (self.stride * 8).ilog2() as usize + 1;
        while bits.pos < bits.end {
            let start = Start::read(&mut bits, packet, width, after_carry)?;
            after_carry = false;
            if start.padding && (start.available >= width || packet + 1 == self.packets) {
                zero_fill(&mut bits)?;
                break;
            }
            if !self.record_start(&mut bits, state, start, width)? {
                break;
            }
        }
        Some(())
    }

    fn record_start(
        &mut self,
        bits: &mut Bits,
        state: &mut Continuation,
        start: Start,
        width: usize,
    ) -> Option<bool> {
        if self.starts.len() >= 4_000_000 {
            return None;
        }
        let at = (start.packet, start.pos as u32);
        if start.available < width || start.length > start.available {
            state.prefix_bits = Default::default();
            state
                .prefix_bits
                .append(bits.clone(), start.available.saturating_sub(width))?;
            self.starts.push(at);
            state.pending = Some((start.available, start.length, start.padding));
            return Some(false);
        }
        let mut head = bits.clone();
        head.end = start.pos + start.length;
        self.record(self.starts.len(), self.read_header(head)?)?;
        self.starts.push(at);
        if start.length < width + 6 {
            return None;
        }
        bits.pos = start.pos + start.length - 1;
        bits.flag()
    }

    fn prefixed_index(
        &mut self,
        r: &mut (impl Read + Seek),
        open: bool,
        state: &mut Continuation,
    ) -> Option<()> {
        let mut data = vec![0; self.stride];
        let width = (self.stride * 8).ilog2() as usize + 1;
        for packet in 0..self.packets {
            crate::index::active()?;
            r.read_exact(&mut data).ok()?;
            let mut bits = Bits::new(&data);
            // Sequence, sync and splice indicators precede the continuation.
            bits.skip(6)?;
            let declared = bits.get(width)?;
            let last = declared == self.stride * 8 && packet + 1 == self.packets;
            if open && last {
                // Only the next packet tells what this means.
                break;
            }
            let carry = Carry::new(&bits, packet, declared, !self.lossless && last)?;
            self.continuation(r, &mut bits, &carry, state)?;
            if state.pending.is_none() {
                self.frame_starts(bits, packet, carry.count != 0, state)?;
            }
        }
        Some(())
    }

    pub(super) fn index(
        &mut self,
        r: &mut (impl Read + Seek),
        base: u64,
        open: bool,
    ) -> Option<()> {
        let mut state = Continuation::default();
        r.seek(SeekFrom::Start(base)).ok()?;
        if self.unprefixed {
            self.unprefixed_index(r, base)?;
        } else {
            self.prefixed_index(r, open, &mut state)?;
        }
        if open && state.pending.take().is_some() {
            self.starts.pop()?;
        }
        let prime = usize::from(!self.lossless);
        if state.pending.is_some()
            || self.starts.len() <= prime
            || (self.starts.len() - prime).checked_mul(self.n)? <= self.removed()
        {
            return None;
        }
        Some(())
    }
}

struct Start {
    packet: u32,
    pos: usize,
    length: usize,
    available: usize,
    padding: bool,
}

impl Start {
    fn read(bits: &mut Bits, packet: u32, width: usize, after_carry: bool) -> Option<Self> {
        let pos = bits.pos;
        let available = bits.end - pos;
        let length = bits.get(width.min(available))?;
        // After a carry a partial zero prefix might also be fill.
        let padding = after_carry && length == 0;
        Some(Self {
            packet,
            pos,
            available,
            length,
            padding,
        })
    }
}

struct Carry {
    count: usize,
    packet: u32,
    capacity: usize,
    width: usize,
    final_fill: bool,
}

struct Span {
    length: usize,
    total: usize,
    payload: usize,
}

impl Carry {
    // The full packet size can denote a continuation including unused fill.
    fn new(bits: &Bits, packet: u32, declared: usize, final_fill: bool) -> Option<Self> {
        let width = bits.end.ilog2() as usize + 1;
        let capacity = bits.end - bits.pos;
        let count = if final_fill { capacity } else { declared };
        if count > capacity {
            return None;
        }
        Some(Self {
            count,
            packet,
            capacity,
            width,
            final_fill,
        })
    }

    fn complete(&self, bits: &mut Bits, available: usize, prefix: usize) -> Option<Span> {
        // The packet boundary may even bisect the length prefix.
        let missing = self.width.saturating_sub(available);
        if self.count == 0 || self.count < missing {
            return None;
        }
        let length = prefix << missing | bits.get(missing)?;
        if length < self.width + 6 {
            return None;
        }
        Some(Span {
            length,
            total: available + self.count,
            payload: self.count - missing,
        })
    }

    fn extended(&self, r: &mut (impl Read + Seek), track: &Track, span: &Span) -> Option<bool> {
        let extend = !track.lossless
            && span.length == track.stride * 8
            && self.count == self.capacity
            && self.packet + 1 < track.packets
            && (span.total > span.length
                || (span.total == span.length && next_has_tail(r, self.width)?));
        if span.total > span.length && !self.final_fill && !extend {
            return None;
        }
        Some(extend)
    }
}

impl Continuation {
    fn continue_frame(&mut self, carry: &Carry, span: Span, _lossless: bool) -> Option<()> {
        // Intermediate packets contain continuation bits only.
        if carry.count != carry.capacity {
            return None;
        }
        #[cfg(feature = "wma-trace")]
        if !_lossless {
            crate::wma_trace::record("pro-long-span");
        }
        self.pending = Some((span.total, span.length, false));
        Some(())
    }
}
