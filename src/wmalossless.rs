// Lossless frames use the WMA Professional packet index but contribute
// samples immediately, without a transform window or a priming frame.
use crate::{bits::Bits, surround::Mixed};

mod state;
pub(crate) use state::State;
mod blocks;
mod prediction;
use blocks::{Block, Weights};
mod reset;
#[cfg(test)]
mod tests;

// Keep the end of the most recent read and a bounded set of seek points.
// Keys identify the next frame to decode, never a partially decoded frame.
#[derive(Default)]
pub(crate) struct Cache {
    tail: Option<(usize, State)>,
    points: std::collections::BTreeMap<usize, State>,
}
impl Cache {
    pub(crate) fn resume(&self, reset: usize, first: usize) -> (usize, State) {
        let mut best = self
            .points
            .range(reset..=first)
            .next_back()
            .map(|(&i, s)| (i, s));
        if let Some((i, s)) = &self.tail
            && (reset..=first).contains(i)
            && best.is_none_or(|(j, _)| *i > j)
        {
            best = Some((*i, s));
        }
        best.map_or_else(|| (reset, State::default()), |(i, s)| (i, s.clone()))
    }
    pub(crate) fn save(&mut self, next: usize, state: &State, last: bool) {
        if next.is_multiple_of(128) {
            self.points.insert(next, state.clone());
            if self.points.len() > 256 {
                self.points.pop_first();
            }
        }
        if last {
            self.tail = Some((next, state.clone()));
        }
    }
}

// In lossless streams the lengths count minimum-sized units. A
// three-unit block is valid, so a transform-size shift is insufficient.
#[derive(Default)]
struct Layout {
    // A nonzero entry marks the start of a block and gives its
    // length in units. Each channel covers the complete frame.
    sizes: [[u8; 16]; 8],
    reset: bool,
    kept: usize,
    windows: bool,
}

fn tail_trim(b: &mut Bits, n: usize, windows: bool) -> Option<usize> {
    // The optional first position does not remove output samples in
    // reference streams. Only the second count trims the reconstructed tail.
    if windows {
        b.skip(8)?;
    } // DRC metadata
    let mut trim = 0;
    if b.flag()? {
        let width = n.checked_ilog2()? as usize + 1;
        if b.flag()? {
            b.skip(width)?;
        }
        if b.flag()? {
            trim = b.get(width)?;
        }
    }

    Some(trim)
}
struct Grid {
    shift: usize,
    channels: usize,
}
impl Grid {
    fn layout(&self, b: &mut Bits, n: usize, windows: bool) -> Option<Layout> {
        let Self { shift, channels } = *self;
        if shift > 4 || channels == 0 || channels > 8 {
            return None;
        }
        let shared = b.flag()? || shift == 0 || channels == 1;
        let mut plan = Layout {
            windows,
            ..Layout::default()
        };
        let units = 1usize << shift;
        let mut cursor = [0usize; 8];
        let positions = &mut cursor[..channels];
        while let Some(start) = positions.iter().min().copied().filter(|&p| p < units) {
            let last = start + 1 == units;
            let explicit = !shared && !last;
            let selected = Self::select(b, positions, start, explicit)?;
            let len = if last { 1 } else { 1 + b.get(shift)? };
            if start + len > units {
                return None;
            }
            plan.place(positions, selected, start, len);
        }

        let trim = tail_trim(b, n, windows)?;
        plan.reset = b.flag()?;
        plan.kept = n.checked_sub(trim)?;
        Some(plan)
    }

    fn select(b: &mut Bits, positions: &[usize], start: usize, explicit: bool) -> Option<u8> {
        let explicit = explicit && positions.iter().filter(|&&p| p == start).count() > 1;
        let mut selected = 0u8;
        for (ch, &pos) in positions.iter().enumerate() {
            if pos == start && (!explicit || b.flag()?) {
                selected |= 1 << ch;
            }
        }
        if selected == 0 {
            return None;
        }
        Some(selected)
    }
}

pub(crate) fn header(
    b: &mut Bits,
    n: usize,
    shift: usize,
    channels: usize,
) -> Option<(bool, usize)> {
    let plan = Grid { shift, channels }.layout(b, n, false)?;
    Some((plan.reset, plan.kept))
}

pub(crate) struct Format<'a> {
    shift: usize,
    mix: &'a [Weights],
    depth: usize,
}

impl<'a> Format<'a> {
    pub(crate) fn new(shift: usize, mix: &'a [Weights], depth: usize) -> Self {
        Self { shift, mix, depth }
    }

    pub(crate) fn decode_frame(
        &self,
        state: &mut State,
        b: &mut Bits,
        frame_width: usize,
        samples: &mut [Mixed],
    ) -> Option<usize> {
        let start = b.pos;
        let end = start.checked_add(b.get(frame_width)?)?;
        if end > b.end
            || end < b.pos + 7
            || samples.is_empty()
            || self.mix.len() > 8
            || !matches!(self.depth, 16 | 24)
        {
            return None;
        }
        b.end = end;

        let (_, kept) = self.payload(state, b, samples, false)?;
        if b.pos + 2 != end || b.flag()? {
            return None;
        }
        b.skip(1)?;
        Some(kept)
    }

    // Windows profile 0x01a1 has no length field. The caller consumes the
    // trailer immediately after the last tile and indexes the next bit.
    pub(crate) fn payload(
        &self,
        state: &mut State,
        b: &mut Bits,
        samples: &mut [Mixed],
        windows: bool,
    ) -> Option<(bool, usize)> {
        let plan = self.layout(b, samples.len(), windows)?;
        self.blocks(state, b, samples, &plan)?;
        Some((plan.reset, plan.kept))
    }
    fn layout(&self, b: &mut Bits, n: usize, windows: bool) -> Option<Layout> {
        let mix = self.mix;
        let shift = self.shift;
        let grid = Grid {
            shift,
            channels: mix.len(),
        };
        grid.layout(b, n, windows)
    }

    fn blocks(
        &self,
        state: &mut State,
        b: &mut Bits,
        samples: &mut [Mixed],
        plan: &Layout,
    ) -> Option<()> {
        let mix = self.mix;
        let unit = samples.len() >> self.shift;
        let mut first = true;
        for (start, size) in plan.intervals(mix.len(), 1 << self.shift) {
            // Read every coded plane for prediction, routing only members of the interval.
            let routing = plan.routing(mix, start, size);
            let reset = if first { plan.reset } else { b.flag()? };
            first = false;
            let block = Block {
                depth: self.depth,
                reset,
                windows: plan.windows,
            };
            block.decode(
                state,
                b,
                &routing[..mix.len()],
                &mut samples[start * unit..(start + size as usize) * unit],
            )?;
        }
        Some(())
    }
}

impl Layout {
    fn place(&mut self, positions: &mut [usize], selected: u8, start: usize, len: usize) {
        for (ch, pos) in positions.iter_mut().enumerate() {
            if selected & (1 << ch) != 0 {
                self.sizes[ch][start] = len as u8;
                *pos += len;
            }
        }
    }

    // Each distinct interval has one payload, in channel order.
    fn intervals(&self, channels: usize, units: usize) -> impl Iterator<Item = (usize, u8)> + '_ {
        (0..units).flat_map(move |start| {
            (0..channels).filter_map(move |ch| {
                let size = self.sizes[ch][start];
                let duplicate = self.sizes[..ch].iter().any(|row| row[start] == size);
                (size != 0 && !duplicate).then_some((start, size))
            })
        })
    }

    fn routing(&self, mix: &[Weights], start: usize, size: u8) -> [Weights; 8] {
        let mut routing = [[0.; 10]; 8];
        for (i, &weights) in mix.iter().enumerate() {
            if self.sizes[i][start] == size {
                routing[i] = weights;
            }
        }
        routing
    }
}
