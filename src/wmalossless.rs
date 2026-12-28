// Lossless frames use the WMA Professional packet index but contribute
// samples immediately, without a transform window or a priming frame.
use crate::bits::Bits;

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

fn predict(
    b: &mut Bits,
    depth: usize,
    order: usize,
    shift: usize,
    decay: usize,
    pcm: &mut [i32],
) -> Option<()> {
    if b.flag()? {
        return None;
    }
    let mut accumulator = (b.get(depth)? as u64) << (decay + 1);
    pcm[0] = signed(b, depth)?;
    let mut weights = [0i32; 256];
    let half = 1i64 << (depth - 1);
    let rounding = (1i64 << shift) / 2;
    for i in 1..pcm.len() {
        // Track the mean of the folded residuals. Round up to the
        // corresponding magnitude before selecting the Rice parameter.
        let mean = accumulator >> decay;
        let error = residual(b, u32::try_from(mean.div_ceil(2)).ok()?)?;
        let folded = ((error as u32) << 1) ^ ((error >> 31) as u32);
        accumulator = accumulator - mean + u64::from(folded);
        let mut sum = rounding;
        // Use the old weights for prediction. A sample's contribution
        // to the next update decreases as it ages through the history.
        for (tap, (&x, w)) in pcm[..i].iter().rev().zip(&mut weights[..order]).enumerate() {
            sum += i64::from(x) * i64::from(*w);
            let step = if tap < order / 16 {
                16
            } else if tap < order / 8 {
                4
            } else {
                2
            };
            *w += step * error.signum() * x.signum();
        }
        let value = (sum >> shift) + i64::from(error);
        if !(-half..half).contains(&value) {
            return None;
        }
        pcm[i] = value as i32;
    }
    Some(())
}

fn mix_plane(samples: &mut [[f32; 2]], values: &[i32], width: usize, weights: [f64; 2]) {
    let scale = 1. / (1u32 << (width - 1)) as f64;
    for (sample, &x) in samples.iter_mut().zip(values) {
        for (dest, weight) in sample.iter_mut().zip(weights) {
            *dest += (x as f64 * scale * weight) as f32;
        }
    }
}

pub(crate) fn decode_frame(
    b: &mut Bits,
    frame_width: usize,
    mix: &[[f64; 2]],
    depth: usize,
    samples: &mut [[f32; 2]],
) -> Option<()> {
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
    let mut filters = [(0, 0); 8];
    let reset = match b.get(3)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let mut decay = 0;
    let mut factor = 1i64;
    if reset {
        // One adaptive filter per channel with no optional prefilters.
        if b.get(5)? != 0 {
            return None;
        }
        for f in &mut filters[..mix.len()] {
            if b.get(3)? != 0 {
                return None;
            }
            let order = 8 * (1 + b.get(7)?);
            if !(16..=256).contains(&order) {
                return None;
            }
            *f = (order, b.get(4)?);
        }
        decay = b.get(3)?;
        factor += b.get(8)? as i64;
    }
    let mut plane = vec![0; samples.len()];
    if b.flag()? {
        let omitted = if b.flag()? { b.get(5)? } else { 0 };
        let width = depth.checked_sub(omitted)?;
        if width == 0 || b.end - b.pos != samples.len() * width * mix.len() + 2 {
            return None;
        }
        for &weights in mix {
            for x in &mut plane {
                *x = signed(b, width)?;
            }
            mix_plane(samples, &plane, width, weights);
        }
    } else {
        if !reset {
            return None;
        }
        let active = b.get(mix.len())?;
        let omitted = if b.flag()? { b.get(5)? } else { 0 };
        if omitted >= depth {
            return None;
        }
        let scale = factor << omitted;
        let half = 1i64 << (depth - 1);
        for (ch, &weights) in mix.iter().enumerate() {
            if active & (1 << (mix.len() - 1 - ch)) != 0 {
                let (order, shift) = filters[ch];
                predict(b, depth, order, shift, decay, &mut plane)?;
                // Restore the common divisor only after prediction.
                for sample in &mut plane {
                    let value = i64::from(*sample) * scale;
                    if !(-half..half).contains(&value) {
                        return None;
                    }
                    *sample = value as i32;
                }
                mix_plane(samples, &plane, depth, weights);
            }
        }
    }
    if b.pos + 2 != end || b.flag()? {
        return None;
    }
    // The packet index already read the final continuation bit.
    b.skip(1)
}
#[cfg(test)]
mod tests {
    use super::*;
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
        let mut samples = [[0.; 2]; 1];
        assert!(decode_frame(&mut Bits::new(&bytes), 5, &[[1.; 2]], 16, &mut samples).is_some());
        assert_eq!(samples, [[-1.; 2]]);
        for limit in 0..28 {
            let mut b = Bits::new(&bytes);
            b.end = limit;
            assert!(decode_frame(&mut b, 5, &[[1.; 2]], 16, &mut samples).is_none());
        }
        let mut invalid = bytes;
        invalid[1] = 0;
        assert!(decode_frame(&mut Bits::new(&invalid), 5, &[[1.; 2]], 16, &mut samples).is_none());
    }
}
