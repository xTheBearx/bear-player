//! Parse window sequences, trims and transform frames.

use super::*;

impl Track {
    pub(super) fn layout(
        b: &mut Bits,
        channels: usize,
        size: usize,
        max_shift: usize,
        mut visit: impl FnMut(usize, usize, usize),
    ) -> Option<()> {
        let shared = max_shift == 0 || b.flag()? || channels == 1;
        // The index only needs to advance to the trim flags, without
        // allocating a window plan for every frame in the file.
        let mut slots = [size; 8];
        let remaining = slots.get_mut(..channels)?;
        // Select a nonempty subset at the earliest unfinished time.
        // The final minimum-size window has no length field.
        while let Some(left) = remaining.iter().copied().max().filter(|&v| v > 0) {
            let mut ready = 0u8;
            for (ch, &v) in remaining.iter().enumerate() {
                if v == left {
                    ready |= 1 << ch;
                }
            }
            if !shared && ready.count_ones() > 1 && left > size >> max_shift {
                for ch in 0..channels {
                    if ready & (1 << ch) != 0 && !b.flag()? {
                        ready &= !(1 << ch);
                    }
                }
                if ready == 0 {
                    return None;
                }
            }
            let shift = if left == size >> max_shift {
                max_shift
            } else {
                match max_shift {
                    1 => b.get(1)?,
                    2 | 4 => {
                        if b.flag()? {
                            1 + b.get(max_shift / 2)?
                        } else {
                            0
                        }
                    }
                    3 => b.get(2)?,
                    _ => return None,
                }
            };
            let n = size >> shift;
            for (ch, v) in remaining.iter_mut().enumerate() {
                if ready & (1 << ch) != 0 {
                    *v = left.checked_sub(n)?;
                    visit(ch, size - left, shift);
                }
            }
        }
        Some(())
    }

    pub(super) fn trim(
        b: &mut Bits,
        channels: usize,
        n: usize,
        drc: bool,
    ) -> Option<std::ops::Range<usize>> {
        if channels > 1 && b.flag()? {
            return None;
        }
        if drc {
            b.skip(8)?;
        }
        if !b.flag()? {
            return Some(0..n);
        }
        let width = n.ilog2() as usize + 1;
        let start = if b.flag()? { b.get(width)? } else { 0 };
        let tail = if b.flag()? { b.get(width)? } else { 0 };
        let end = n.checked_sub(tail)?;
        (start <= end).then_some(start..end)
    }

    pub(super) fn frame(&self, mut b: Bits<'_>) -> Option<ProFrame> {
        let pos = b.pos;
        let width = (self.stride * 8).ilog2() as usize + 1;
        let length = b.get(width)?;
        let end = pos.checked_add(length)?;
        if end > b.end || end < b.pos + 6 {
            return None;
        }
        // A packet-sized length may be a lower bound. Only the assembled
        // bits are available to the coefficient reader in that case.
        let saturated = length == self.stride * 8;
        if !saturated {
            b.end = end;
        }
        let max_shift = self.window.len() - 1;
        let mut layout = vec![Vec::new(); self.channels];
        Self::layout(
            &mut b,
            self.channels,
            self.n,
            max_shift,
            |ch, start, shift| layout[ch].push((start, shift)),
        )?;
        let keep = Self::trim(&mut b, self.channels, self.n, self.drc)?;
        let mut blocks = vec![Vec::new(); self.channels];
        let mut history = vec![None; self.channels];

        // Subframes with identical start and length share a transform
        // header. Break ties in channel order, not mask transmission order.
        while let Some((_, &(start, shift))) = layout
            .iter()
            .enumerate()
            .filter_map(|(ch, plan)| Some((ch, plan.get(blocks[ch].len())?)))
            .min_by_key(|(_, (start, _))| *start)
        {
            let members = (0..self.channels)
                .filter(|&ch| layout[ch].get(blocks[ch].len()) == Some(&(start, shift)))
                .collect::<Vec<_>>();
            let planes = self.block(&mut b, shift, start == 0, &members, &mut history)?;
            for (ch, plane) in members.into_iter().zip(planes) {
                blocks[ch].push(plane);
            }
        }
        // Padding is not necessarily zero. The final bit links frames.
        b.skip(2)?;
        // Fill may occupy the remainder of the last packet, never a
        // whole extra packet. Ignore byte alignment beyond the last bit.
        if b.pos < end
            || (!saturated && b.pos != end)
            || (saturated && b.end - b.pos >= self.stride * 8 - 6 - width)
        {
            return None;
        }
        Some(ProFrame {
            planes: blocks,
            keep,
        })
    }
}
