// Lossless frames use the WMA Professional packet index but contribute
// samples immediately, without a transform window or a priming frame.
use crate::{bits::Bits, surround::Mixed};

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
    fn apply(&mut self, planes: &mut [Vec<i32>], active: usize) -> Option<()> {
        let limit = self.weights.last()?.len();
        let channels = planes.len();
        for i in 0..planes[0].len() {
            for (ch, (plane, weights)) in planes.iter_mut().zip(&mut self.weights).enumerate() {
                if active & (1 << (channels - 1 - ch)) != 0 {
                    let error = plane[i];
                    let mut sum = (1i32 << self.shift) / 2;
                    for (&x, w) in self.history.iter().rev().zip(weights) {
                        sum = sum.wrapping_add(x.wrapping_mul(i32::from(*w)));
                        *w = w.wrapping_add((error.signum() * x.signum()) as i16);
                    }
                    plane[i] = error.checked_add(sum >> self.shift)?;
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
        if let Some((i, s)) = &self.tail {
            if (reset..=first).contains(i) && best.is_none_or(|(j, _)| *i > j) {
                best = Some((*i, s));
            }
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

fn predict(
    b: &mut Bits,
    depth: usize,
    joint: bool,
    channel: &mut Channel,
    decay: usize,
    reset: bool,
    pcm: &mut [i32],
) -> Option<()> {
    if b.flag()? {
        // Optional per-plane position. Its width tracks the frame size.
        // Varying the position leaves reference PCM unchanged.
        b.skip(pcm.len().checked_ilog2()? as usize)?;
    }
    let precision = depth + usize::from(joint);
    if reset {
        channel.accumulator = (b.get(depth)? as u64) << (decay + 1);
        pcm[0] = signed(b, precision)?;
    }
    let mut accumulator = channel.accumulator;
    for sample in &mut pcm[usize::from(reset)..] {
        // Track the mean of the folded residuals. Round up to the
        // corresponding magnitude before selecting the Rice parameter.
        let mean = accumulator >> decay;
        let error = residual(b, u32::try_from(mean.div_ceil(2)).ok()?)?;
        let folded = ((error as u32) << 1) ^ ((error >> 31) as u32);
        accumulator = accumulator - mean + u64::from(folded);
        *sample = error;
    }
    channel.accumulator = accumulator;
    // Undo the encoder's cascade from the last filter to the first.
    for stage in channel.stages.iter_mut().rev() {
        reconstruct(stage, reset, pcm, depth)?;
    }
    Some(())
}

fn reconstruct(filter: &mut Filter, reset: bool, pcm: &mut [i32], depth: usize) -> Option<()> {
    let order = filter.weights.len();
    let shift = filter.shift;
    let mut history = std::mem::take(&mut filter.history);
    let offset = history.len();
    // A plane silent at reset starts with empty history. Its first
    // continuation carries residuals for every sample, including index zero.
    history.extend_from_slice(pcm);
    let half = 1i32 << (depth - 1);
    if reset {
        history[offset] = pcm[0].clamp(-half, half - 1);
    }
    let weights = &mut filter.weights;
    let rounding = (1i32 << shift) / 2;
    for i in offset + usize::from(reset)..history.len() {
        let error = history[i];
        let mut sum = rounding;
        // Use the old weights for prediction. A sample's contribution
        // to the next update decreases as it ages through the history.
        for (tap, (&x, w)) in history[..i]
            .iter()
            .rev()
            .zip(&mut weights[..order])
            .enumerate()
        {
            sum = sum.wrapping_add(x.wrapping_mul(i32::from(*w)));
            let step = if tap < order / 16 {
                16
            } else if tap < order / 8 {
                4
            } else {
                2
            };
            // The reset frame adapts at twice the normal rate.
            let fast = reset || i - 1 - tap < filter.fast_prefix;
            let delta = (if fast { step } else { step / 2 }) * error.signum() * x.signum();
            *w = w.wrapping_add(delta as i16);
        }
        // Intermediate differences can exceed the output bit depth.
        // Check the PCM range only in restore, after all inverse filters.
        let value = error.checked_add(sum >> shift)?;
        pcm[i - offset] = value;
        // Only the feedback path saturates. The next filter receives
        // the full intermediate difference.
        history[i] = value.clamp(-half, half - 1);
    }

    // The reset rate persists for the unwritten part of a partially
    // filled circular delay line until those samples age out.
    filter.fast_prefix = if reset && pcm.len() >= order {
        (order - pcm.len() % order) % order
    } else {
        0
    };
    filter.history = history[history.len().saturating_sub(order)..].to_vec();
    Some(())
}

fn restore(plane: &mut [i32], scale: i64, half: i64) -> Option<()> {
    for sample in plane {
        let value = i64::from(*sample) * scale;
        if !(-half..half).contains(&value) {
            return None;
        }
        *sample = value as i32;
    }
    Some(())
}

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
}

fn layout(b: &mut Bits, n: usize, shift: usize, channels: usize, windows: bool) -> Option<Layout> {
    if shift > 4 || channels == 0 || channels > 8 {
        return None;
    }
    let shared = b.flag()? || shift == 0 || channels == 1;
    let mut plan = Layout::default();
    let units = 1usize << shift;
    let mut cursor = [0usize; 8];
    let positions = &mut cursor[..channels];
    while let Some(start) = positions.iter().min().copied().filter(|&p| p < units) {
        let last = start + 1 == units;
        let explicit = !shared && !last && positions.iter().filter(|&&p| p == start).count() > 1;
        let mut selected = 0u8;
        for (ch, &pos) in positions.iter().enumerate() {
            if pos == start && (!explicit || b.flag()?) {
                selected |= 1 << ch;
            }
        }
        if selected == 0 {
            return None;
        }
        let len = if last { 1 } else { 1 + b.get(shift)? };
        if start + len > units {
            return None;
        }
        for (ch, pos) in positions.iter_mut().enumerate() {
            if selected & (1 << ch) != 0 {
                plan.sizes[ch][start] = len as u8;
                *pos += len;
            }
        }
    }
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
    plan.reset = b.flag()?;
    plan.kept = n.checked_sub(trim)?;
    Some(plan)
}

pub(crate) fn header(
    b: &mut Bits,
    n: usize,
    shift: usize,
    channels: usize,
) -> Option<(bool, usize)> {
    let plan = layout(b, n, shift, channels, false)?;
    Some((plan.reset, plan.kept))
}

pub(crate) fn decode_frame(
    state: &mut State,
    b: &mut Bits,
    frame_width: usize,
    shift: usize,
    mix: &[Weights],
    depth: usize,
    samples: &mut [Mixed],
) -> Option<usize> {
    let start = b.pos;
    let end = start.checked_add(b.get(frame_width)?)?;
    if end > b.end
        || end < b.pos + 7
        || samples.is_empty()
        || mix.len() > 8
        || !matches!(depth, 16 | 24)
    {
        return None;
    }
    b.end = end;

    let (_, kept) = payload(state, b, shift, mix, depth, samples, false)?;
    if b.pos + 2 != end || b.flag()? {
        return None;
    }
    b.skip(1)?;
    Some(kept)
}

// Windows profile 0x01a1 has no length field. The caller consumes the
// trailer immediately after the last tile and indexes the next bit.
pub(crate) fn payload(
    state: &mut State,
    b: &mut Bits,
    shift: usize,
    mix: &[Weights],
    depth: usize,
    samples: &mut [Mixed],
    windows: bool,
) -> Option<(bool, usize)> {
    let plan = layout(b, samples.len(), shift, mix.len(), windows)?;
    let unit = samples.len() >> shift;
    let mut first = true;
    for start in 0..1usize << shift {
        for ch in 0..mix.len() {
            let size = plan.sizes[ch][start];
            if size == 0 || plan.sizes[..ch].iter().any(|row| row[start] == size) {
                continue;
            }
            // Each distinct interval has one payload, in channel order.
            // Read every coded plane for prediction, routing only members
            // of the interval to the output.
            let mut routing = [[0.; 10]; 8];
            for (i, &weights) in mix.iter().enumerate() {
                if plan.sizes[i][start] == size {
                    routing[i] = weights;
                }
            }
            let reset = if first { plan.reset } else { b.flag()? };
            first = false;
            decode_block(
                state,
                b,
                reset,
                windows,
                &routing[..mix.len()],
                depth,
                &mut samples[start * unit..(start + size as usize) * unit],
            )?;
        }
    }
    Some((plan.reset, plan.kept))
}

fn decode_block(
    state: &mut State,
    b: &mut Bits,
    reset: bool,
    windows: bool,
    mix: &[Weights],
    depth: usize,
    samples: &mut [Mixed],
) -> Option<()> {
    if reset {
        if b.flag()? {
            #[cfg(feature = "wma-trace")]
            crate::wma_trace::record("lossless-arithmetic");
            return None;
        } // arithmetic coding
        let fixed = b.flag()?;
        state.joint = b.flag()?;
        if state.joint && mix.len() != 2 {
            return None;
        }
        let cross = b.flag()?;
        state.fixed = if fixed {
            Some(FixedFilter::read(b, mix.len())?)
        } else {
            None
        };
        state.cross = None;
        if cross {
            let order = 2 * (1 + b.get(4)?) * mix.len();
            let shift = b.get(4)?;
            let mut weights: Vec<_> = (0..mix.len()).map(|ch| vec![0; order + ch]).collect();
            if b.flag()? {
                let width = seed_width(b, shift)?;
                for (ch, row) in weights.iter_mut().enumerate() {
                    // Previous sample times are newest first, but within
                    // each time the channels are written left to right.
                    for group in row[ch..].chunks_exact_mut(mix.len()) {
                        for weight in group.iter_mut().rev() {
                            *weight = b.get(width)? as i16;
                        }
                    }
                }
                // Coefficients for the current sample follow the complete
                // history matrix, in lower triangular channel order.
                for (ch, row) in weights.iter_mut().enumerate() {
                    for weight in row[..ch].iter_mut().rev() {
                        *weight = b.get(width)? as i16;
                    }
                }
            }
            state.cross = Some(CrossFilter {
                shift,
                weights,
                history: Default::default(),
            });
        }
        let seeded = b.flag()?;
        // Filter orders precede the shifts within each channel.
        state.channels.clear();
        for _ in mix {
            let count = 1 + b.get(3)?;
            let mut stages = Vec::with_capacity(count);
            for _ in 0..count {
                let order = 8 * (1 + b.get(7)?);
                if !(8..=256).contains(&order) {
                    return None;
                }
                stages.push(Filter {
                    weights: vec![0; order],
                    ..Filter::default()
                });
            }
            for stage in &mut stages {
                stage.shift = b.get(4)?;
            }
            if seeded {
                for stage in &mut stages {
                    stage.read_weights(b)?;
                }
            }
            state.channels.push(Channel {
                stages,
                accumulator: 0,
            });
        }
        state.decay = b.get(3)?;
        state.factor = 1 + b.get(8)? as i64;
    }
    let mut plane = vec![0; samples.len()];
    if b.flag()? {
        let omitted = if b.flag()? { b.get(5)? } else { 0 };
        #[cfg(feature = "wma-trace")]
        crate::wma_trace::record("lossless-literal");
        // Literal planes bypass the predictor and leave history intact.
        let width = depth.checked_sub(omitted)?;
        if width == 0 || b.end - b.pos < samples.len() * width * mix.len() + 1 {
            return None;
        }
        for &weights in mix {
            for x in &mut plane {
                *x = signed(b, width)?;
            }
            mix_plane(samples, &plane, width, weights);
        }
    } else {
        if state.channels.len() != mix.len() {
            return None;
        }
        let active = b.get(mix.len())?;
        if windows && b.flag()? {
            return None; // LPC
        }
        let omitted = if b.flag()? { b.get(5)? } else { 0 };
        if omitted >= depth {
            return None;
        }
        let scale = state.factor << omitted;
        let half = 1i64 << (depth - 1);
        let mut planes = Vec::with_capacity(mix.len());
        for (ch, channel) in state.channels.iter_mut().enumerate() {
            let mut values = if ch == 0 {
                std::mem::take(&mut plane)
            } else {
                vec![0; samples.len()]
            };
            if active & (1 << (mix.len() - 1 - ch)) != 0 {
                #[cfg(feature = "wma-trace")]
                crate::wma_trace::record("lossless-prediction");
                // Profile bit 8 rescales the entire active delay line.
                if windows {
                    for stage in &mut channel.stages {
                        stage.fast_prefix = 0;
                    }
                }
                predict(
                    b,
                    depth,
                    state.joint,
                    channel,
                    state.decay,
                    reset,
                    &mut values,
                )?;
            }
            planes.push(values);
        }
        if let Some(cross) = &mut state.cross {
            cross.apply(&mut planes, active)?;
        }
        if state.joint {
            let [mid, side] = planes.as_mut_slice() else {
                return None;
            };
            // The side signal is right minus left. Round the half
            // difference down even for negative odd differences.
            for (left, right) in mid.iter_mut().zip(side) {
                *left = left.checked_sub(*right >> 1)?;
                *right = right.checked_add(*left)?;
            }
        }
        for (ch, (values, &weights)) in planes.iter_mut().zip(mix).enumerate() {
            if let Some(fixed) = &mut state.fixed {
                fixed.apply(ch, values)?;
            }
            restore(values, scale, half)?;
            mix_plane(samples, values, depth, weights);
        }
    }
    Some(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_layout_bounds() {
        // Empty masks cannot advance any channel.
        assert!(layout(&mut Bits::new(&[0; 8]), 512, 2, 2, false).is_none());
        // Left uses a full frame. Right selects two halves. The last
        // ready channel and the last unit both have implicit fields.
        let data = [0b01010010];
        for end in 0..=7 {
            let mut bits = Bits::new(&data);
            bits.end = end;
            let parsed = layout(&mut bits, 512, 1, 2, false);
            assert_eq!(parsed.is_some(), end == 7);
            if let Some(plan) = parsed {
                assert_eq!(plan.sizes[0][..2], [2, 0]);
                assert_eq!(plan.sizes[1][..2], [1, 1]);
                assert!(plan.reset);
            }
        }
    }

    #[test]
    fn seed_width_boundaries() {
        for (shift, bits) in [
            (0, 0),
            (1, 1),
            (2, 2),
            (3, 2),
            (4, 3),
            (7, 3),
            (8, 4),
            (15, 4),
        ] {
            for end in 0..=bits {
                let mut b = Bits::new(&[0xff]);
                b.end = end;
                assert_eq!(
                    seed_width(&mut b, shift),
                    (end == bits).then_some(1 + (1 << bits))
                );
                assert_eq!(b.pos, if end == bits { bits } else { 0 });
            }
        }
    }

    #[test]
    fn difference_range_is_checked_after_integration() {
        for depth in [16, 24] {
            let half = 1i32 << (depth - 1);
            let mut filter = FixedFilter {
                shift: 0,
                coefficients: vec![1],
                history: vec![Default::default()],
            };
            let mut values = [-half, 2 * half - 1, 1 - 2 * half];
            filter.apply(0, &mut values).unwrap();
            assert_eq!(values, [-half, half - 1, -half]);
            restore(&mut values, 1, half.into()).unwrap();
            let mut invalid = [-1];
            filter.apply(0, &mut invalid).unwrap();
            assert!(restore(&mut invalid, 1, half.into()).is_none());
            assert!(restore(&mut [half / 2], 2, half.into()).is_none());
        }
    }

    #[test]
    fn reject_overflow_in_predictor_sum() {
        let mut stage = Filter {
            shift: 0,
            weights: vec![1; 8],
            history: vec![1],
            ..Filter::default()
        };
        assert!(reconstruct(&mut stage, false, &mut [i32::MAX], 16).is_none());
        let mut cross = CrossFilter {
            shift: 0,
            weights: vec![vec![1, 0]],
            history: [-1].into(),
        };
        assert!(cross.apply(&mut [vec![i32::MIN]], 1).is_none());
    }

    #[test]
    fn predictor_seed_bounds() {
        let mut filter = Filter {
            weights: vec![0; 24],
            shift: 15,
            ..Filter::default()
        };
        // Five count bits, four width bits, then two six-bit weights.
        let data = 0b00001_0100_000100_111110_00000000000u32.to_be_bytes();
        for end in 0..=21 {
            let mut b = Bits::new(&data);
            b.end = end;
            assert_eq!(filter.read_weights(&mut b).is_some(), end == 21);
        }
        assert_eq!(&filter.weights[..3], &[8192, -4096, 0]);
        // A five-bit count can exceed this non-power-of-two order.
        assert!(filter.read_weights(&mut Bits::new(&[0xff; 80])).is_none());
    }

    #[test]
    fn seek_cache_respects_resets_and_limits() {
        let mut cache = Cache::default();
        for i in 1..=257 {
            cache.save(128 * i, &State::default(), false);
        }
        assert_eq!(cache.points.len(), 256);
        assert_eq!(cache.resume(0, 192).0, 0);
        cache.save(300, &State::default(), true);
        assert_eq!(cache.resume(0, 299).0, 256);
        assert_eq!(cache.resume(0, 320).0, 300);
        assert_eq!(cache.resume(301, 320).0, 301);
        assert_eq!(cache.resume(301, 384).0, 384);
    }

    #[test]
    fn rice_remainder_and_escape_bounds() {
        // 32 unary ones, terminator, four-bit extension of 9, remainder 2.
        let word = format!("{}0{:05b}100110", "1".repeat(32), 3);
        let mut data = [0; 6];
        for (i, x) in word.bytes().enumerate() {
            data[i / 8] |= (x - b'0') << (7 - i % 8);
        }
        for end in 0..=word.len() {
            let mut bits = Bits::new(&data);
            bits.end = end;
            assert_eq!(residual(&mut bits, 3), (end == word.len()).then_some(83));
        }
        assert_eq!(residual(&mut Bits::new(&[255; 6]), 0), None);
        assert_eq!(residual(&mut Bits::new(&[0b10000000]), 1), Some(-1));
        assert_eq!(residual(&mut Bits::new(&[0b11000000]), 0), Some(1));
    }

    #[test]
    fn reject_truncated_or_nonliteral_frames() {
        // Five-bit length, 0001 literal, no omitted bits, one signed word.
        let bytes = 0xE0A00000u32.to_be_bytes();
        let mut samples = [[0.; 10]; 1];
        assert!(
            decode_frame(
                &mut State::default(),
                &mut Bits::new(&bytes),
                5,
                0,
                &[[1.; 10]],
                16,
                &mut samples
            )
            .is_some()
        );
        assert_eq!(samples, [[-1.; 10]]);
        for limit in 0..28 {
            let mut b = Bits::new(&bytes);
            b.end = limit;
            assert!(
                decode_frame(
                    &mut State::default(),
                    &mut b,
                    5,
                    0,
                    &[[1.; 10]],
                    16,
                    &mut samples
                )
                .is_none()
            );
        }
        let mut invalid = bytes;
        invalid[1] = 0;
        assert!(
            decode_frame(
                &mut State::default(),
                &mut Bits::new(&invalid),
                5,
                0,
                &[[1.; 10]],
                16,
                &mut samples
            )
            .is_none()
        );
    }
}
