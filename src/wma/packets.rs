//! Choose a packet layout and probe activity without advancing playback.

use super::*;

impl Track {
    // A long silent introduction is identical in both WMA1 layouts.
    // Bound each lookahead, deferring the next one until playback reaches
    // the first packet for which no decision has been made.
    pub(super) fn select_layout(
        &mut self,
        r: &mut impl Read,
        first: usize,
        history: &History,
    ) -> Option<()> {
        let (limit, more) = self.probe_limit(first)?;
        self.probe_at = None;
        let mut alternate = self.alternate_bands();
        let mut probe = Vec::new();
        let mut count = limit.min(16);
        loop {
            crate::index::active()?;
            let old = probe.len();
            probe.resize(count * self.stride, 0);
            r.read_exact(&mut probe[old..]).ok()?;

            let Some((active, next)) = self.compare_layouts(&probe, first, history, &mut alternate)
            else {
                return Some(());
            };
            if count == limit {
                // Retry only when a silent prefix or lone active packet prevented a decision.
                self.probe_at = (active < 2 && more && next > first).then_some(next);
                return Some(());
            }
            count = (2 * count).min(limit);
        }
    }
    fn probe_limit(&self, first: usize) -> Option<(usize, bool)> {
        let packets = if self.starts.is_empty() {
            self.frames
        } else {
            self.starts.len()
        };
        let remaining = packets.checked_sub(first)?;
        let limit = remaining.min(256).min((1024 * 1024) / self.stride);
        Some((limit, remaining > limit))
    }

    fn probe_count(&self, data: &[u8]) -> usize {
        // With a reservoir the final packet only supplies continuation bits.
        (data.len() / self.stride).saturating_sub(usize::from(!self.starts.is_empty()))
    }

    fn alternate_bands(&self) -> Vec<Vec<usize>> {
        let mut alternate = Vec::new();
        if !self.lsp {
            let max_shift = self.windows.len() - 1;
            alternate = (0..=max_shift)
                .map(|shift| alternate_grid(self.rate, self.n, shift, max_shift))
                .collect();
        }
        alternate
    }

    fn compare_layouts(
        &mut self,
        probe: &[u8],
        first: usize,
        history: &History,
        alternate: &mut Vec<Vec<usize>>,
    ) -> Option<(usize, usize)> {
        // A flat VLC envelope can also parse as a shorter envelope
        // followed by extra coefficients. Compare the same prefix in
        // both layouts until a later block breaks the tie.
        let ordinary = self.probe_activity(probe, first, history.clone());
        self.compact_noise = self.noise.is_some();
        std::mem::swap(&mut self.alternate, alternate);
        let legacy = self.probe_activity(probe, first, history.clone());
        if ordinary.is_none() && legacy.is_some_and(|(active, _)| active >= 2) {
            return None;
        }
        self.compact_noise = false;
        std::mem::swap(&mut self.alternate, alternate);
        legacy
    }

    // Playback and layout probes must use the same bit offsets. Keep the
    // original header in place so WMA1 stereo alignment is unchanged.
    pub(super) fn read_packet<'a>(
        &self,
        r: &mut (impl Read + Seek),
        packet: usize,
        bytes: &'a mut Vec<u8>,
        continuation: &mut [u8],
    ) -> Option<(Bits<'a>, usize)> {
        bytes.truncate(self.stride);
        r.read_exact(bytes).ok()?;
        if self.starts.is_empty() {
            return Some((Bits::new(bytes), packet + 1));
        }
        let start = self.starts.get(packet)?.1;
        let mut limit = self.stride * 8;
        let mut next = self.frames;
        if let Some(&(f, to)) = self.starts.get(packet + 1) {
            next = f;
            self.append_continuation(r, to, bytes, continuation)?;
            limit += to - self.header_bits;
        }
        Some((
            Bits {
                data: bytes,
                pos: start,
                end: limit,
            },
            next,
        ))
    }

    fn append_continuation(
        &self,
        r: &mut (impl Read + Seek),
        to: usize,
        bytes: &mut Vec<u8>,
        continuation: &mut [u8],
    ) -> Option<()> {
        let len = to.div_ceil(8);
        r.read_exact(&mut continuation[..len]).ok()?;
        r.seek(SeekFrom::Current(-(len as i64))).ok()?;
        let mut extra = Bits::new(&continuation[..len]);
        extra.skip(self.header_bits)?;

        while extra.pos < to {
            let take = 8.min(to - extra.pos);
            bytes.push((extra.get(take)? << (8 - take)) as u8);
        }
        Some(())
    }

    fn probe_activity(
        &self,
        data: &[u8],
        first: usize,
        mut history: History,
    ) -> Option<(usize, usize)> {
        let mut active = 0;
        let mut reader = Cursor::new(data);
        let mut bytes = vec![0; self.stride];
        let mut continuation = vec![0; self.stride];
        let mut frame = self.starts.get(first).map_or(first, |s| s.0);
        let limit = self.probe_count(data);
        let mut first_active = first + limit;
        for packet in first..first + limit {
            let (mut bits, next) =
                self.read_packet(&mut reader, packet, &mut bytes, &mut continuation)?;
            self.check_transition(&bits, &mut history)?;
            let before = history.active_blocks;
            while frame < next {
                self.frame(&mut bits, &mut history, false)?;
                frame += 1;
            }
            if before != history.active_blocks {
                first_active = first_active.min(packet);
                active += 1;
            }
            zero_fill(bits)?;
        }
        Some((active, first_active))
    }
    fn check_transition(&self, bits: &Bits, history: &mut History) -> Option<()> {
        if self.starts.is_empty() {
            return Some(());
        }
        // The new packet repeats the preceding block size and
        // the size announced for its successor. A wrong layout
        // can consume padding as coefficients but leave a
        // contradictory transition at the next boundary.
        if let Some((prev, current)) = history.sizes.take() {
            let mut header = bits.clone();
            if header.get(self.size_bits) != Some(prev)
                || header.get(self.size_bits) != Some(current)
            {
                return None;
            }
        }
        Some(())
    }
}
fn zero_fill(mut bits: Bits) -> Option<()> {
    while bits.pos < bits.end {
        if bits.get((bits.end - bits.pos).min(24)) != Some(0) {
            return None;
        }
    }
    Some(())
}
