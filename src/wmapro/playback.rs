//! Collect split WMA Professional frames and decode a seek range.
use super::{Bits, MAX_GROUP_BITS, Media, Read, Seek, SeekFrom, Track};
use std::ops::Range;

/// Continue across packet headers without inserting byte-alignment gaps.
fn append_tail(
    data: &mut Vec<u8>,
    mut tail: Bits,
    mut end: usize,
    mut left: usize,
) -> Option<usize> {
    if end + left > MAX_GROUP_BITS {
        return None;
    }
    data.resize((end + left).div_ceil(8), 0);
    while left > 0 {
        let room = 8 - end % 8;
        let take = left.min(room);
        data[end / 8] |= (tail.get(take)? << (room - take)) as u8;
        end += take;
        left -= take;
    }
    Some(end)
}

impl Track {
    /// Assemble all frames starting in the given unprefixed packet.
    pub(super) fn packet_group<'a>(
        &self,
        r: &mut (impl Read + Seek),
        base: u64,
        first: u32,
        data: &'a mut Vec<u8>,
    ) -> Option<(u32, Bits<'a>)> {
        let stride = self.stride;
        let width = (stride * 8).ilog2() as usize + 1;
        r.seek(SeekFrom::Start(
            base.checked_add(first as u64 * stride as u64)?,
        ))
        .ok()?;
        data.resize(stride, 0);
        r.read_exact(data).ok()?;
        let mut header = Bits::new(data);
        header.skip(6)?;
        let carry = header.get(width)?;
        let pos = header.pos + carry;
        let end = header.end;
        if pos >= end || (first == 0 && carry != 0) {
            return None;
        }
        let (next, end) = self.group_tail(r, first + 1, end, data)?;
        Some((next, Bits { data, pos, end }))
    }

    fn group_tail(
        &self,
        r: &mut impl Read,
        mut next: u32,
        mut end: usize,
        data: &mut Vec<u8>,
    ) -> Option<(u32, usize)> {
        let width = (self.stride * 8).ilog2() as usize + 1;
        let mut extra = vec![0; self.stride];
        while next < self.packets {
            crate::index::active()?;
            r.read_exact(&mut extra).ok()?;
            let mut tail = Bits::new(&extra);
            tail.skip(6)?;
            let declared = tail.get(width)?;
            let payload = tail.end - tail.pos;
            if declared > self.stride * 8 {
                return None;
            }
            end = append_tail(data, tail, end, declared.min(payload))?;
            if declared < payload {
                break;
            }
            next += 1;
        }
        Some((next, end))
    }
}

struct Packets {
    data: Vec<u8>,
    extra: Vec<u8>,
    cached: Option<u32>,
    group_end: usize,
}
struct Span {
    extended: bool,
    end: usize,
    pos: usize,
    length: Option<usize>,
}

impl Span {
    fn read(mut b: Bits, extended: bool, width: usize) -> Self {
        let pos = b.pos;
        let end = b.end;
        let length = b.get(width);
        Self {
            pos,
            end,
            length,
            extended,
        }
    }
    fn complete(&self, last: bool) -> bool {
        self.length.is_some_and(|n| n <= self.end - self.pos) && (!self.extended || last)
    }
}

impl Packets {
    fn append(&mut self, track: &Track, span: Span) -> Option<usize> {
        let Span {
            extended,
            end,
            pos,
            length,
        } = span;
        let width = (track.stride * 8).ilog2() as usize + 1;
        let mut tail = Bits::new(&self.extra);
        tail.skip(6)?;
        let declared = tail.get(width)?;
        let final_fill = !track.lossless && declared == track.stride * 8;
        let left = if final_fill {
            tail.end - tail.pos
        } else {
            declared
        };
        if left == 0
            || left > tail.end - tail.pos
            || (!final_fill && !extended && end - pos + left > length.unwrap_or((1 << width) - 1))
        {
            return None;
        }
        append_tail(&mut self.data, tail, end, left)
    }

    fn new(stride: usize) -> Self {
        Self {
            data: vec![0; stride],
            extra: vec![0; stride],
            cached: None,
            group_end: 0,
        }
    }
    fn frame(
        &mut self,
        track: &Track,
        r: &mut (impl Read + Seek),
        base: u64,
        index: usize,
    ) -> Option<Bits<'_>> {
        let (packet, offset) = track.starts[index];
        let pos = offset as usize;
        self.load(track, r, base, packet)?;
        let end = if track.unprefixed {
            self.group_end
        } else {
            let payload_end = self.assemble(track, r, index)?;
            // Prefixed lossless frames use their own bit count and read
            // the final byte including padding, as in the packet decoder.
            if track.lossless {
                self.data.len() * 8
            } else {
                payload_end
            }
        };
        Some(Bits {
            data: &self.data,
            pos,
            end,
        })
    }

    fn load(
        &mut self,
        track: &Track,
        r: &mut (impl Read + Seek),
        base: u64,
        packet: u32,
    ) -> Option<()> {
        if self.cached != Some(packet) {
            if track.unprefixed {
                self.group_end = track.packet_group(r, base, packet, &mut self.data)?.1.end;
            } else {
                r.seek(SeekFrom::Start(
                    base.checked_add(packet as u64 * track.stride as u64)?,
                ))
                .ok()?;
                self.data.truncate(track.stride);
                r.read_exact(&mut self.data).ok()?;
            }
            self.cached = Some(packet);
        }
        Some(())
    }

    fn assemble(&mut self, track: &Track, r: &mut impl Read, index: usize) -> Option<usize> {
        let (packet, offset) = track.starts[index];
        let pos = offset as usize;
        let mut end = track.stride * 8;
        let width = end.ilog2() as usize + 1;
        // Reassemble payload bits without inserting byte-alignment
        // gaps. A saturated tail can exceed the length prefix,
        // but must end in the last indexed packet.
        let extended = track.extended_final && index + 1 == track.starts.len();
        let mut current = packet;
        loop {
            let bits = Bits {
                data: &self.data,
                pos,
                end,
            };
            let frame = Span::read(bits, extended, width);
            if frame.complete(current + 1 == track.packets) {
                break;
            }
            current += 1;
            if current >= track.packets {
                return None;
            }
            crate::index::active()?;
            r.read_exact(&mut self.extra).ok()?;
            end = self.append(track, frame)?;
        }
        Some(end)
    }
}

impl Track {
    pub(super) fn lossless_format(&self) -> crate::wmalossless::Format<'_> {
        crate::wmalossless::Format::new(self.window.len() - 1, &self.mix, self.depth as usize)
    }

    fn lossless_frame(
        &self,
        mut frame: Bits,
        state: &mut crate::wmalossless::State,
        index: usize,
    ) -> Option<Vec<crate::surround::Mixed>> {
        let width = (self.stride * 8).ilog2() as usize + 1;
        let mut all = vec![[0.; 10]; self.n];
        let format = self.lossless_format();
        let kept = if self.unprefixed {
            format.payload(state, &mut frame, &mut all, true)?.1
        } else {
            format.decode_frame(state, &mut frame, width, &mut all)?
        };
        if kept != self.origin(index + 1) - self.origin(index) {
            return None;
        }

        all.truncate(kept);
        Some(all)
    }
    pub(super) fn range(
        &self,
        r: &mut (impl Read + Seek),
        base: u64,
        m: &mut Media,
        frames: Range<usize>,
    ) -> Option<()> {
        let prime = usize::from(!self.lossless);
        if frames.start >= self.starts.len() - prime {
            return None;
        }
        m.origin = self.origin(frames.start);
        m.rate = self.rate as u32;
        m.samples.clear();
        let end = (frames.end + prime).min(self.starts.len());
        let frames = frames.start..end;
        if self.lossless {
            self.lossless_range(r, base, m, frames)
        } else {
            self.transform_range(r, base, m, frames)
        }
    }

    fn lossless_range(
        &self,
        r: &mut (impl Read + Seek),
        base: u64,
        m: &mut Media,
        frames: Range<usize>,
    ) -> Option<()> {
        let first = frames.start;
        let limit = frames.end;
        let mut packets = Packets::new(self.stride);
        let wide = self.wide();
        let (start, mut state) = self.resume(first)?;
        for index in start..limit {
            // A fully discarded frame contributes neither PCM nor
            // predictor state. Partial frames still update all taps.
            if self.origin(index) == self.origin(index + 1) {
                continue;
            }
            crate::index::active()?;

            let bits = packets.frame(self, r, base, index)?;
            let all = self.lossless_frame(bits, &mut state, index)?;
            if index >= first {
                m.samples.add(wide, all)
            }
            self.checkpoint(index + 1, limit, &state)?;
        }
        Some(())
    }

    fn checkpoint(
        &self,
        next: usize,
        limit: usize,
        state: &crate::wmalossless::State,
    ) -> Option<()> {
        if next == limit || next.is_multiple_of(128) {
            self.prediction
                .lock()
                .ok()?
                .save(next, state, next == limit);
        }
        Some(())
    }

    fn wide(&self) -> bool {
        self.mix.iter().any(|w| w[2..] != [0.; 8])
    }

    fn resume(&self, first: usize) -> Option<(usize, crate::wmalossless::State)> {
        let reset = self.resets[..self.resets.partition_point(|&i| i <= first)]
            .last()
            .copied()
            .unwrap_or(0);
        Some(self.prediction.lock().ok()?.resume(reset, first))
    }

    fn transform_range(
        &self,
        r: &mut (impl Read + Seek),
        base: u64,
        m: &mut Media,
        frames: Range<usize>,
    ) -> Option<()> {
        let mut packets = Packets::new(self.stride);
        let mut previous = vec![vec![0.; self.n]; self.channels];
        let mut out = vec![[0.; 10]; 2 * self.n];
        let wide = self.wide();
        let first = frames.start;
        for index in frames {
            crate::index::active()?;
            let bits = packets.frame(self, r, base, index)?;
            let decoded = self.frame(bits)?;
            self.join(&mut out, &mut previous, decoded.planes);
            if index > first {
                if decoded.keep.len() != self.origin(index) - self.origin(index - 1) {
                    return None;
                }
                m.samples
                    .add(wide, out[decoded.keep].iter().map(|v| v.map(|x| x as f32)))
            }
            out.copy_within(self.n.., 0);
            out[self.n..].fill([0.; 10]);
        }
        Some(())
    }
    fn join(&self, out: &mut [[f64; 10]], previous: &mut [Vec<f64>], planes: Vec<Vec<Vec<f64>>>) {
        for (ch, blocks) in planes.into_iter().enumerate() {
            let mut center = self.n / 2;
            for block in blocks {
                let (front, back) = block.split_at(block.len() / 2);
                self.overlap(out, center, (&previous[ch], front), self.mix[ch]);
                previous[ch].clear();
                previous[ch].extend_from_slice(back);
                center += front.len();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_continues_partial_byte_without_padding_and_honours_limit() {
        let mut data = vec![0b10100000];
        let input = Bits::new(&[0b01101110]);
        assert_eq!(append_tail(&mut data, input, 3, 8), Some(11));
        assert_eq!(data, [0b10101101, 0b11000000]);
        let before = data.clone();
        assert_eq!(
            append_tail(&mut data, Bits::new(&[0]), MAX_GROUP_BITS, 1),
            None
        );
        assert_eq!(data, before);
    }
}
