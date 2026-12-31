//! Restore predicted samples and enforce the reconstruction precision.

use super::*;

pub(super) fn predict(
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

pub(super) fn reconstruct(
    filter: &mut Filter,
    reset: bool,
    pcm: &mut [i32],
    depth: usize,
) -> Option<()> {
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
