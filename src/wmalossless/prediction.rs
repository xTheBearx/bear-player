//! Restore predicted samples and enforce the reconstruction precision.

use super::state::{Channel, Filter};
use crate::bits::Bits;

pub(super) fn signed(b: &mut Bits, width: usize) -> Option<i32> {
    let sign = 1i32 << (width - 1);
    Some(((b.get(width)? as i32) ^ sign) - sign)
}

pub(super) fn residual(b: &mut Bits, previous: u32) -> Option<i32> {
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

pub(super) struct Prediction {
    pub(super) depth: usize,
    pub(super) reset: bool,
    pub(super) joint: bool,
    pub(super) decay: usize,
}

impl Prediction {
    pub(super) fn predict(
        &self,
        b: &mut Bits,
        channel: &mut Channel,
        pcm: &mut [i32],
    ) -> Option<()> {
        let Self {
            depth,
            joint,
            decay,
            reset,
        } = *self;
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
        self.residuals(b, channel, &mut pcm[usize::from(reset)..])?;
        // Undo the encoder's cascade from the last filter to the first.
        for stage in channel.stages.iter_mut().rev() {
            reconstruct(stage, reset, pcm, depth)?;
        }
        Some(())
    }

    fn residuals(&self, b: &mut Bits, channel: &mut Channel, pcm: &mut [i32]) -> Option<()> {
        let mut accumulator = channel.accumulator;
        for sample in pcm {
            // Track the mean of the folded residuals. Round up to the
            // corresponding magnitude before selecting the Rice parameter.
            let mean = accumulator >> self.decay;
            let error = residual(b, u32::try_from(mean.div_ceil(2)).ok()?)?;
            let folded = ((error as u32) << 1) ^ ((error >> 31) as u32);
            accumulator = accumulator - mean + u64::from(folded);
            *sample = error;
        }
        channel.accumulator = accumulator;
        Some(())
    }
}

pub(super) fn reconstruct(
    filter: &mut Filter,
    reset: bool,
    pcm: &mut [i32],
    depth: usize,
) -> Option<()> {
    let mut history = std::mem::take(&mut filter.history);
    let offset = history.len();
    // A plane silent at reset starts with empty history. Its first
    // continuation carries residuals for every sample, including index zero.
    history.extend_from_slice(pcm);
    let half = 1i32 << (depth - 1);
    if reset {
        history[offset] = pcm[0].clamp(-half, half - 1);
    }
    for i in offset + usize::from(reset)..history.len() {
        let error = history[i];
        let sum = filter.weighted_sum(&history[..i], error, reset);
        // Intermediate differences can exceed the output bit depth.
        // Check the PCM range only in restore, after all inverse filters.
        let value = error.checked_add(sum >> filter.shift)?;
        pcm[i - offset] = value;
        // Only the feedback path saturates. The next filter receives
        // the full intermediate difference.
        history[i] = value.clamp(-half, half - 1);
    }

    filter.save_history(reset, pcm.len(), &history);
    Some(())
}

impl Filter {
    fn save_history(&mut self, reset: bool, n: usize, history: &[i32]) {
        let order = self.weights.len();
        // The reset rate persists for the unwritten part of a partially
        // filled circular delay line until those samples age out.
        self.fast_prefix = if reset && n >= order {
            (order - n % order) % order
        } else {
            0
        };
        self.history = history[history.len().saturating_sub(order)..].to_vec();
    }

    fn weighted_sum(&mut self, history: &[i32], error: i32, reset: bool) -> i32 {
        let order = self.weights.len();
        let mut sum = (1i32 << self.shift) / 2;
        // Use the old weights for prediction. A sample's contribution
        // to the next update decreases as it ages through the history.
        for (tap, (&x, w)) in history.iter().rev().zip(&mut self.weights).enumerate() {
            sum = sum.wrapping_add(x.wrapping_mul(i32::from(*w)));
            let step = if tap < order / 16 {
                16
            } else if tap < order / 8 {
                4
            } else {
                2
            };
            // The reset frame adapts at twice the normal rate.
            let fast = reset || history.len() - 1 - tap < self.fast_prefix;
            let delta = (if fast { step } else { step / 2 }) * error.signum() * x.signum();
            *w = w.wrapping_add(delta as i16);
        }
        sum
    }
}

pub(super) fn restore(plane: &mut [i32], scale: i64, half: i64) -> Option<()> {
    for sample in plane {
        let value = i64::from(*sample) * scale;
        if !(-half..half).contains(&value) {
            return None;
        }
        *sample = value as i32;
    }
    Some(())
}
