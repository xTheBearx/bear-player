// WMA Lossless literal subframes. The packet index is shared with WMA
// Professional, but these samples have no transform delay or overlap.
use crate::bits::Bits;

pub(crate) fn raw(
    b: &mut Bits,
    frame_width: usize,
    mix: &[[f64; 2]],
    depth: usize,
    samples: &mut [[f32; 2]],
) -> Option<()> {
    let start = b.pos;
    let end = start.checked_add(b.get(frame_width)?)?;
    if end > b.end || end < b.pos + 7 {
        return None;
    }
    b.end = end;
    // Only a single, independently coded literal block is supported.
    if b.get(4)? != 1 {
        return None;
    }
    let omitted = if b.flag()? { b.get(5)? } else { 0 };
    let width = depth.checked_sub(omitted)?;
    if width == 0 || b.end - b.pos != samples.len() * width * mix.len() + 2 {
        return None;
    }
    let sign = 1i32 << (width - 1);
    for weights in mix {
        for sample in samples.iter_mut() {
            let bits = b.get(width)? as i32;
            // Normalize in the transmitted precision. Restoring the
            // omitted zero bits and dividing by full scale is equivalent.
            let value = ((bits ^ sign) - sign) as f64 / sign as f64;
            for (dest, weight) in sample.iter_mut().zip(weights) {
                *dest += (value * weight) as f32;
            }
        }
    }
    // The packet index already read the final continuation bit.
    if b.flag()? {
        return None;
    }
    b.skip(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_truncated_or_nonliteral_frames() {
        // Five-bit length, 0001 literal, no omitted bits, one signed word.
        let bytes = 0xE0A00000u32.to_be_bytes();
        let mut samples = [[0.; 2]; 1];
        assert!(raw(&mut Bits::new(&bytes), 5, &[[1.; 2]], 16, &mut samples).is_some());
        assert_eq!(samples, [[-1.; 2]]);
        for limit in 0..28 {
            let mut b = Bits::new(&bytes);
            b.end = limit;
            assert!(raw(&mut b, 5, &[[1.; 2]], 16, &mut samples).is_none());
        }
        let mut invalid = bytes;
        invalid[1] = 0;
        assert!(raw(&mut Bits::new(&invalid), 5, &[[1.; 2]], 16, &mut samples).is_none());
    }
}
