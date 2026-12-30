//! Collect split WMA Professional frames and decode a seek range.
use super::{Bits, MAX_GROUP_BITS, Media, Read, Seek, SeekFrom, Track, packet_group};
struct Packets {
    data: Vec<u8>,
    extra: Vec<u8>,
    cached: Option<u32>,
    group_end: usize,
}
impl Packets {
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
        if self.cached != Some(packet) {
            if track.unprefixed {
                self.group_end =
                    packet_group(r, base, packet, track.packets, track.stride, &mut self.data)?
                        .1
                        .end;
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
            let mut b = Bits::new(&self.data);
            b.pos = pos;
            b.end = end;
            let length = b.get(width);
            if length.is_some_and(|n| n <= end - pos) && (!extended || current + 1 == track.packets)
            {
                break;
            }
            current += 1;
            if current >= track.packets {
                return None;
            }
            crate::index::active()?;
            r.read_exact(&mut self.extra).ok()?;
            let mut tail = Bits::new(&self.extra);
            tail.skip(6)?;
            let declared = tail.get(width)?;
            let final_fill = !track.lossless && declared == track.stride * 8;
            let mut left = if final_fill {
                tail.end - tail.pos
            } else {
                declared
            };
            if left == 0
                || left > tail.end - tail.pos
                || end + left > MAX_GROUP_BITS
                || (!final_fill
                    && !extended
                    && end - pos + left > length.unwrap_or((1 << width) - 1))
            {
                return None;
            }
            self.data.resize((end + left).div_ceil(8), 0);
            while left > 0 {
                let room = 8 - end % 8;
                let take = left.min(room);
                self.data[end / 8] |= (tail.get(take)? << (room - take)) as u8;
                end += take;
                left -= take;
            }
        }

        Some(end)
    }
}

impl Track {
    fn lossless_frame(
        &self,
        mut frame: Bits,
        state: &mut crate::wmalossless::State,
        index: usize,
    ) -> Option<Vec<crate::surround::Mixed>> {
        let width = (self.stride * 8).ilog2() as usize + 1;
        let mut all = vec![[0.; 10]; self.n];
        let kept = if self.unprefixed {
            crate::wmalossless::payload(
                state,
                &mut frame,
                self.window.len() - 1,
                &self.mix,
                self.depth as usize,
                &mut all,
                true,
            )?
            .1
        } else {
            crate::wmalossless::decode_frame(
                state,
                &mut frame,
                width,
                self.window.len() - 1,
                &self.mix,
                self.depth as usize,
                &mut all,
            )?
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
        first: usize,
        count: usize,
    ) -> Option<()> {
        if first >= self.starts.len() - usize::from(!self.lossless) {
            return None;
        }
        m.origin = self.origin(first);
        m.rate = self.rate as u32;
        m.samples.clear();

        let mut packets = Packets::new(self.stride);
        let mut previous = vec![vec![0.; self.n]; self.channels];
        let mut out = vec![[0.; 10]; 2 * self.n];
        let mut primed = false;
        let wide = self.mix.iter().any(|w| w[2..] != [0.; 8]);
        let limit = (first + count + usize::from(!self.lossless)).min(self.starts.len());
        let (start, mut state) = if self.lossless {
            let reset = self.resets[..self.resets.partition_point(|&i| i <= first)]
                .last()
                .copied()
                .unwrap_or(0);
            self.prediction.lock().ok()?.resume(reset, first)
        } else {
            (first, Default::default())
        };
        for index in start..limit {
            // A fully discarded frame contributes neither PCM nor
            // predictor state. Partial frames still update all taps.
            if self.lossless && self.origin(index) == self.origin(index + 1) {
                continue;
            }
            crate::index::active()?;

            let bits = packets.frame(self, r, base, index)?;
            if self.lossless {
                let all = self.lossless_frame(bits, &mut state, index)?;
                if index >= first {
                    m.samples.add(wide, all)
                }
                let next = index + 1;
                if next == limit || next.is_multiple_of(128) {
                    self.prediction
                        .lock()
                        .ok()?
                        .save(next, &state, next == limit);
                }
                continue;
            }

            let decoded = self.frame(bits)?;
            for (ch, blocks) in decoded.planes.into_iter().enumerate() {
                let mut center = self.n / 2;
                for block in blocks {
                    let (front, back) = block.split_at(block.len() / 2);
                    self.overlap(&mut out, center, &previous[ch], front, self.mix[ch]);
                    previous[ch].clear();
                    previous[ch].extend_from_slice(back);
                    center += front.len();
                }
            }
            if primed {
                if decoded.keep.len() != self.origin(index) - self.origin(index - 1) {
                    return None;
                }
                m.samples
                    .add(wide, out[decoded.keep].iter().map(|v| v.map(|x| x as f32)))
            }
            primed = true;
            out.copy_within(self.n.., 0);
            out[self.n..].fill([0.; 10]);
        }
        Some(())
    }
}
