//! Read each distinct channel interval and reconstruct its coded planes.
use super::prediction::{Prediction, restore, signed};
use super::state::State;
use crate::{bits::Bits, surround::Mixed};

/// Gains of a channel in what `samples` hold.
pub(super) type Weights = [f64; 10];
fn mix_plane(samples: &mut [Mixed], values: &[i32], width: usize, weights: Weights) {
    let scale = 1. / (1u32 << (width - 1)) as f64;
    for (sample, &x) in samples.iter_mut().zip(values) {
        for (dest, weight) in sample.iter_mut().zip(weights) {
            *dest += (x as f64 * scale * weight) as f32;
        }
    }
}

pub(super) struct Block {
    pub(super) depth: usize,
    pub(super) reset: bool,
    pub(super) windows: bool,
}

pub(super) fn restore_stereo(planes: &mut [Vec<i32>]) -> Option<()> {
    let [mid, side] = planes else {
        return None;
    };
    // The side signal is right minus left. Round the half
    // difference down even for negative odd differences.
    for (left, right) in mid.iter_mut().zip(side) {
        *left = left.checked_sub(*right >> 1)?;
        *right = right.checked_add(*left)?;
    }

    Some(())
}
fn literal_samples(
    b: &mut Bits,
    samples: &mut [Mixed],
    mix: &[Weights],
    depth: usize,
) -> Option<()> {
    let mut plane = vec![0; samples.len()];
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

    Some(())
}
impl Block {
    pub(super) fn decode(
        &self,
        state: &mut State,
        b: &mut Bits,
        mix: &[Weights],
        samples: &mut [Mixed],
    ) -> Option<()> {
        if self.reset {
            state.reset(b, mix.len())?;
        }
        if b.flag()? {
            return literal_samples(b, samples, mix, self.depth);
        }
        if state.channels.len() != mix.len() {
            return None;
        }
        let (active, omitted) = self.parameters(b, mix.len())?;
        let mut planes = self.planes(state, b, active, samples.len())?;
        if let Some(cross) = &mut state.cross {
            cross.apply(&mut planes, active)?;
        }
        if state.joint {
            restore_stereo(&mut planes)?;
        }
        let scale = state.factor << omitted;
        self.mix(state, scale, &mut planes, Output { mix, samples })
    }

    fn parameters(&self, b: &mut Bits, channels: usize) -> Option<(usize, usize)> {
        let active = b.get(channels)?;
        if self.windows && b.flag()? {
            return None; // LPC
        }
        let omitted = if b.flag()? { b.get(5)? } else { 0 };
        if omitted >= self.depth {
            return None;
        }
        Some((active, omitted))
    }

    fn planes(
        &self,
        state: &mut State,
        b: &mut Bits,
        active: usize,
        n: usize,
    ) -> Option<Vec<Vec<i32>>> {
        let prediction = Prediction {
            depth: self.depth,
            joint: state.joint,
            decay: state.decay,
            reset: self.reset,
        };
        let channels = state.channels.len();
        let mut planes = Vec::with_capacity(channels);
        for (ch, channel) in state.channels.iter_mut().enumerate() {
            let mut values = vec![0; n];
            if active & (1 << (channels - 1 - ch)) != 0 {
                #[cfg(feature = "wma-trace")]
                crate::wma_trace::record("lossless-prediction");
                // Profile bit 8 rescales the entire active delay line.
                if self.windows {
                    channel.stages.iter_mut().for_each(|s| s.fast_prefix = 0);
                }
                prediction.predict(b, channel, &mut values)?;
            }
            planes.push(values);
        }
        Some(planes)
    }

    fn mix(
        &self,
        state: &mut State,
        scale: i64,
        planes: &mut [Vec<i32>],
        out: Output,
    ) -> Option<()> {
        let Output { mix, samples } = out;
        let depth = self.depth;
        let half = 1i64 << (depth - 1);
        for (ch, (values, &weights)) in planes.iter_mut().zip(mix).enumerate() {
            if let Some(fixed) = &mut state.fixed {
                fixed.apply(ch, values)?;
            }
            restore(values, scale, half)?;
            mix_plane(samples, values, depth, weights);
        }
        Some(())
    }
}

struct Output<'a> {
    mix: &'a [Weights],
    samples: &'a mut [Mixed],
}
