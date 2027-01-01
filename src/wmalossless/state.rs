//! Predictor coefficients, channel history and lossless reconstruction state.
use crate::bits::Bits;

// Both adaptive predictors use signed 16-bit weights and a wrapping
// 32-bit dot product. The reconstructed sample is range checked separately.
#[derive(Clone, Default)]
pub(super) struct Filter {
    pub(super) shift: usize,
    pub(super) fast_prefix: usize,
    pub(super) weights: Vec<i16>,
    pub(super) history: Vec<i32>,
}

// The seed width minus two occupies just enough bits to represent
// the shift. With shift zero the width is implicitly two.
pub(super) fn seed_width(b: &mut Bits, shift: usize) -> Option<usize> {
    let bits = (usize::BITS - shift.leading_zeros()) as usize;
    Some(2 + b.get(bits)?)
}

impl Filter {
    pub(super) fn read_weights(&mut self, b: &mut Bits) -> Option<()> {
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
pub(super) struct Channel {
    pub(super) accumulator: u64,
    pub(super) stages: Vec<Filter>,
}

#[derive(Clone, Default)]
pub(crate) struct State {
    pub(super) channels: Vec<Channel>,
    pub(super) joint: bool,
    pub(super) fixed: Option<FixedFilter>,
    pub(super) cross: Option<CrossFilter>,
    pub(super) decay: usize,
    pub(super) factor: i64,
}

#[derive(Clone)]
pub(super) struct FixedFilter {
    pub(super) shift: usize,
    pub(super) coefficients: Vec<i16>,
    pub(super) history: Vec<std::collections::VecDeque<i32>>,
}
impl FixedFilter {
    pub(super) fn read(b: &mut Bits, channels: usize) -> Option<Self> {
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
    pub(super) fn apply(&mut self, ch: usize, values: &mut [i32]) -> Option<()> {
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
pub(super) struct CrossFilter {
    pub(super) shift: usize,
    pub(super) weights: Vec<Vec<i16>>,
    pub(super) history: std::collections::VecDeque<i32>,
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

    pub(super) fn apply(&mut self, planes: &mut [Vec<i32>], active: usize) -> Option<()> {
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
