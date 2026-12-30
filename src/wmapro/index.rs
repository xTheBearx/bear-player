//! WMA Professional and Lossless frame indexing across packet boundaries.
use super::{Bits, MAX_GROUP_BITS, Prefix, Read, Seek, SeekFrom, Track, packet_group};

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
            Self::layout(&mut bits, channels, n, max_shift, |_, _, _| {})?;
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
        let Self {
            n,
            packets,
            stride,
            depth,
            ..
        } = *self;
        let max_shift = self.window.len() - 1;
        let mut data = vec![0; stride];
        let mut packet = 0;
        let mut state = Default::default();
        let mut pcm = vec![[0.; 10]; n];
        while packet < packets {
            let (next, mut bits) = packet_group(r, base, packet, packets, stride, &mut data)?;
            loop {
                crate::index::active()?;
                if self.starts.len() >= 4_000_000 || bits.pos >= stride * 8 {
                    return None;
                }
                let offset = bits.pos as u32;
                pcm.fill([0.; 10]);
                let info = crate::wmalossless::payload(
                    &mut state,
                    &mut bits,
                    max_shift,
                    &self.mix,
                    depth as usize,
                    &mut pcm,
                    true,
                )?;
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
        packet: u32,
        carry: usize,
        final_fill: bool,
        state: &mut Continuation,
    ) -> Option<()> {
        let Self {
            stride,
            lossless,
            packets,
            ..
        } = *self;
        let width = (stride * 8).ilog2() as usize + 1;
        let Some((available, prefix, padding)) = state.pending.take() else {
            return (carry == 0).then_some(());
        };
        if padding && carry == 0 {
            // A zero suffix was fill. No trim has been recorded for it.
            self.starts.pop()?;
            return Some(());
        }
        // The packet boundary may even bisect the length prefix.
        let missing = width.saturating_sub(available);
        let capacity = bits.end - bits.pos;
        if carry == 0 || carry < missing {
            return None;
        }
        let length = prefix << missing | bits.get(missing)?;
        let total = available + carry;
        if length < width + 6 || total + self.starts.last()?.1 as usize > MAX_GROUP_BITS {
            return None;
        }

        let extend = !lossless
            && length == stride * 8
            && carry == capacity
            && packet + 1 < packets
            && (total > length || (total == length && next_has_tail(r, width)?));
        if total > length && !final_fill && !extend {
            return None;
        }
        self.extended_final |= extend;
        state.prefix_bits.append(bits.clone(), carry - missing)?;
        if total >= length && !extend {
            let info = self.read_header(state.prefix_bits.bits())?;
            self.record(self.starts.len() - 1, info)?;
            bits.skip(carry - missing)?;
        } else {
            // An intermediate packet must be all continuation.
            // Keep the original frame start as the only index entry.
            if carry != capacity {
                return None;
            }
            #[cfg(feature = "wma-trace")]
            if !lossless {
                crate::wma_trace::record("pro-long-span");
            }
            state.pending = Some((total, length, false));
        }
        Some(())
    }

    fn frame_starts(
        &mut self,
        mut bits: Bits,
        packet: u32,
        mut after_carry: bool,
        state: &mut Continuation,
    ) -> Option<()> {
        let width = (self.stride * 8).ilog2() as usize + 1;
        let packets = self.packets;
        while bits.pos < bits.end {
            let pos = bits.pos;
            let available = bits.end - pos;
            let length = bits.get(width.min(available))?;
            // A completed continuation can be followed by zero fill
            // in any packet. Fewer than width zero bits could also
            // start the next prefix. Let the next carry decide.
            let possible_padding = after_carry && length == 0;
            after_carry = false;
            if possible_padding && (available >= width || packet + 1 == packets) {
                zero_fill(&mut bits)?;
                break;
            }
            if self.starts.len() >= 4_000_000 {
                return None;
            }
            if available < width || length > available {
                state.prefix_bits = Default::default();
                state
                    .prefix_bits
                    .append(bits.clone(), available.saturating_sub(width))?;
            } else {
                let mut head = bits.clone();
                head.end = pos + length;

                self.record(self.starts.len(), self.read_header(head)?)?;
            }
            self.starts.push((packet, pos as u32));
            if available < width || length > available {
                state.pending = Some((available, length, possible_padding));
                break;
            }
            if length < width + 6 {
                return None;
            }
            bits.pos = pos + length - 1;
            if !bits.flag()? {
                break;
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
        let Self {
            n,
            lossless,
            packets,
            stride,
            ..
        } = *self;
        let mut state = Continuation::default();
        r.seek(SeekFrom::Start(base)).ok()?;
        if self.unprefixed {
            self.unprefixed_index(r, base)?;
        } else {
            let mut data = vec![0; stride];
            let width = (stride * 8).ilog2() as usize + 1;
            for packet in 0..packets {
                crate::index::active()?;
                r.read_exact(&mut data).ok()?;
                let mut bits = Bits::new(&data);
                // Packet sequence, sync and splice indicators. The sync flag
                // is set on ordinary packets from the Windows encoder.
                bits.skip(6)?;
                let declared = bits.get(width)?;
                if open && declared == stride * 8 && packet + 1 == packets {
                    // Only the next packet tells what this means.
                    break;
                }
                // The encoder uses the whole packet size as a sentinel
                // for the last continuation, including unused tail space.
                let final_fill = !lossless && declared == stride * 8 && packet + 1 == packets;
                let carry = if final_fill {
                    bits.end - bits.pos
                } else {
                    declared
                };
                if carry > bits.end - bits.pos {
                    return None;
                }

                self.continuation(r, &mut bits, packet, carry, final_fill, &mut state)?;
                if state.pending.is_none() {
                    self.frame_starts(bits, packet, carry != 0, &mut state)?;
                }
            }
        }
        if open && state.pending.take().is_some() {
            self.starts.pop()?;
        }
        if state.pending.is_some()
            || self.starts.len() <= usize::from(!lossless)
            || (self.starts.len() - usize::from(!lossless)).checked_mul(n)? <= self.removed()
        {
            return None;
        }

        Some(())
    }
}
