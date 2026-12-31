// Lossless frames use the WMA Professional packet index but contribute
// samples immediately, without a transform window or a priming frame.
use crate::{bits::Bits, surround::Mixed};

mod reset;
#[cfg(test)]
mod tests;
fn signed(b: &mut Bits, width: usize) -> Option<i32> {
    let sign = 1i32 << (width - 1);
    Some(((b.get(width)? as i32) ^ sign) - sign)
}

fn residual(b: &mut Bits, previous: u32) -> Option<i32> {
    // The remainder width is ceil(log2(previous magnitude)), with no
    // remainder bits after either zero or one.
    let k = (u32::BITS - previous.saturating_sub(1).leading_zeros()) as usize;
    let mut q = 0u64;
    while b.flag()? {
        q += 1;
        if q > 32 {
            return None;
        }
    }
    if q == 32 {
        let bits = b.get(5)? + 1;
        q += b.get(bits)? as u64;
    }
    if q > (u32::MAX >> k) as u64 {
        return None;
    }
    let folded = (q << k) | b.get(k)? as u64;
    let v = u32::try_from(folded).ok()?;
    Some(((v >> 1) as i32) ^ -((v & 1) as i32))
}

// Both adaptive predictors use signed 16-bit weights and a wrapping
// 32-bit dot product. The reconstructed sample is range checked separately.
#[derive(Clone, Default)]
struct Filter {
    shift: usize,
    fast_prefix: usize,
    weights: Vec<i16>,
    history: Vec<i32>,
}

// The seed width minus two occupies just enough bits to represent
// the shift. With shift zero the width is implicitly two.
fn seed_width(b: &mut Bits, shift: usize) -> Option<usize> {
    let bits = (usize::BITS - shift.leading_zeros()) as usize;
    Some(2 + b.get(bits)?)
}

impl Filter {
    fn read_weights(&mut self, b: &mut Bits) -> Option<()> {
        let bits = self.weights.len().next_power_of_two().ilog2() as usize;
        let count = 1 + b.get(bits)?;
        let width = seed_width(b, self.shift)?;
        for weight in self.weights.get_mut(..count)? {
            // Align the transmitted fraction to the stage's binary
            // point before interpreting the low word as signed.
            let raw = b.get(width)? as u64;
            let aligned = (raw << (self.shift + 2)) >> width;
            *weight = aligned as i16;
        }
        Some(())
    }
}

#[derive(Clone, Default)]
struct Channel {
    accumulator: u64,
    stages: Vec<Filter>,
}

#[derive(Clone, Default)]
pub(crate) struct State {
    channels: Vec<Channel>,
    joint: bool,
    fixed: Option<FixedFilter>,
    cross: Option<CrossFilter>,
    decay: usize,
    factor: i64,
}

#[derive(Clone)]
struct FixedFilter {
    shift: usize,
    coefficients: Vec<i16>,
    history: Vec<std::collections::VecDeque<i32>>,
}
impl FixedFilter {
    fn read(b: &mut Bits, channels: usize) -> Option<Self> {
        let count = 1 + b.get(4)?;
        let shift = b.get(4)?;
        let coefficients = (0..count)
            .map(|_| Some((1 + b.get(shift)?) as i16))
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            shift,
            coefficients,
            history: vec![Default::default(); channels],
        })
    }
    fn apply(&mut self, ch: usize, values: &mut [i32]) -> Option<()> {
        let history = self.history.get_mut(ch)?;
        for sample in values {
            // The filter shifts the signed low word of the dot product.
            let sum: i32 = history
                .iter()
                .rev()
                .zip(&self.coefficients)
                .fold(0i32, |sum, (&x, &k)| {
                    sum.wrapping_add(x.wrapping_mul(i32::from(k)))
                });
            *sample = sample.checked_add(sum >> self.shift)?;
            if history.len() == self.coefficients.len() {
                history.pop_front();
            }
            history.push_back(*sample);
        }
        Some(())
    }
}

// Two to 32 prior sample times. Later channels can also use the
// channels already reconstructed at the current sample time.
#[derive(Clone, Default)]
struct CrossFilter {
    shift: usize,
    weights: Vec<Vec<i16>>,
    history: std::collections::VecDeque<i32>,
}
impl CrossFilter {
    fn sample(
        history: &std::collections::VecDeque<i32>,
        weights: &mut [i16],
        shift: usize,
        error: i32,
    ) -> Option<i32> {
        let mut sum = (1i32 << shift) / 2;
        for (&x, w) in history.iter().rev().zip(weights) {
            sum = sum.wrapping_add(x.wrapping_mul(i32::from(*w)));
            *w = w.wrapping_add((error.signum() * x.signum()) as i16);
        }
        error.checked_add(sum >> shift)
    }

    fn apply(&mut self, planes: &mut [Vec<i32>], active: usize) -> Option<()> {
        let limit = self.weights.last()?.len();
        let channels = planes.len();
        for i in 0..planes[0].len() {
            for (ch, (plane, weights)) in planes.iter_mut().zip(&mut self.weights).enumerate() {
                if active & (1 << (channels - 1 - ch)) != 0 {
                    plane[i] = Self::sample(&self.history, weights, self.shift, plane[i])?;
                }
                if self.history.len() == limit {
                    self.history.pop_front();
                }
                self.history.push_back(plane[i]);
            }
        }
        Some(())
    }
}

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

mod prediction;
#[cfg(test)]
use prediction::reconstruct;
use prediction::restore;
/// Gains of a channel in what `samples` hold.
type Weights = [f64; 10];
fn mix_plane(samples: &mut [Mixed], values: &[i32], width: usize, weights: Weights) {
    let scale = 1. / (1u32 << (width - 1)) as f64;
    for (sample, &x) in samples.iter_mut().zip(values) {
        for (dest, weight) in sample.iter_mut().zip(weights) {
            *dest += (x as f64 * scale * weight) as f32;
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

mod blocks;
#[cfg(test)]
use blocks::restore_stereo;
use blocks::{Block, Prediction};
