// AV1 section 8.2. Cumulative probabilities are Q15 with an adaptation
// counter after the final (implicit probability-one) boundary.
use crate::bits::Bits;
/// Adaptive AV1 arithmetic decoder for one tile.
pub struct Symbols<'a> {
    bits: Bits<'a>,
    range: usize,
    value: usize,
    used: usize,
    update: bool,
}
impl<'a> Symbols<'a> {
    pub fn new(tile: &'a [u8], update: bool) -> Option<Self> {
        if tile.is_empty() {
            return None;
        }
        let mut bits = Bits::new(tile);
        let n = bits.end.min(15);
        let value = 32767 ^ (bits.get(n)? << (15 - n));
        Some(Self {
            bits,
            range: 32768,
            value,
            used: 0,
            update,
        })
    }
    /// Decode one symbol. Pass Q15 cumulative probabilities ending at 32768,
    /// followed by a single observation counter in the range 0..=32.
    pub fn read(&mut self, cdf: &mut [usize]) -> Option<usize> {
        let n = cdf.len().checked_sub(1)?;
        if !(2..=16).contains(&n)
            || cdf[n] > 32
            || cdf[n - 1] != 32768
            || cdf[..n].windows(2).any(|w| w[0] > w[1])
        {
            return None;
        }
        let mut top = self.range;
        for i in 0..n {
            let inv = 32768usize.checked_sub(cdf[i])?;
            let low = (((self.range >> 8) * (inv >> 6)) >> 1) + 4 * (n - i - 1);
            if self.value < low {
                top = low;
                continue;
            }
            let width = top.checked_sub(low)?;
            let shift = 15usize.checked_sub(width.checked_ilog2()? as usize)?;
            self.used += shift;
            if self.used >= self.bits.end {
                return None;
            }
            let actual = shift.min(self.bits.end - self.bits.pos);
            let fill = self.bits.get(actual)? << (shift - actual);
            self.value = (((self.value - low + 1) << shift) - 1) ^ fill;
            self.range = width << shift;
            if self.update {
                let rate =
                    3 + (cdf[n] > 15) as usize + (cdf[n] > 31) as usize + n.ilog2().min(2) as usize;
                for (k, v) in cdf[..n - 1].iter_mut().enumerate() {
                    if k < i {
                        *v -= *v >> rate
                    } else {
                        *v += (32768 - *v) >> rate
                    }
                }
                cdf[n] = (cdf[n] + 1).min(32);
            }
            return Some(i);
        }
        None
    }
    pub fn finish(&self) -> Option<()> {
        let mut b = self.bits.clone();
        b.pos = self.used;
        if !b.flag()? {
            return None;
        }
        while b.pos < b.end {
            if b.get((b.end - b.pos).min(32))? != 0 {
                return None;
            }
        }
        Some(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lossless_midgray_tile() {
        // libaom 64x64, 8-bit 4:2:0, lossless. One unsplit block,
        // DC predictors and a zero token for every 4x4 transform.
        let mut s = Symbols::new(&[0x32, 0x4c, 0x7f, 0x40], true).unwrap();
        assert_eq!(
            s.read(&mut [
                20137, 21547, 23078, 29566, 29837, 30261, 30524, 30892, 31724, 32768, 0
            ]),
            Some(0)
        );
        assert_eq!(s.read(&mut [31671, 32768, 0]), Some(0));
        assert_eq!(
            s.read(&mut [
                15588, 17027, 19338, 20218, 20682, 21110, 21825, 23244, 24189, 28165, 29093, 30466,
                32768, 0
            ]),
            Some(0)
        );
        assert_eq!(
            s.read(&mut [
                22631, 24152, 25378, 25661, 25986, 26520, 27055, 27923, 28244, 30059, 30941, 31961,
                32768, 0
            ]),
            Some(0)
        );
        for (p, n) in [(5892, 256), (9961, 128)] {
            let mut cdf = [p, 32768, 0];
            for _ in 0..n {
                assert_eq!(s.read(&mut cdf), Some(1))
            }
            assert_eq!(cdf[2], 32);
        }
        assert_eq!(s.used, 25);
        s.finish().unwrap();
    }
}
