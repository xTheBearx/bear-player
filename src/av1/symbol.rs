//! Arithmetic decoder of tile data (section 8.2 of the specification).

/// Reads adaptive symbols from one tile. Data past the end reads as zero.
pub struct Symbols<'a> {
    data: &'a [u8],
    pos: usize,
    /// The spec's SymbolValue in the top 16 bits followed by inverted input.
    value: u64,
    range: u32,
    /// Valid bits below the top 16.
    bits: i32,
    update: bool,
}
impl<'a> Symbols<'a> {
    pub fn new(data: &'a [u8], update: bool) -> Self {
        let mut s = Self {
            data,
            pos: 0,
            value: 0,
            range: 1 << 15,
            bits: -15,
            update,
        };
        s.fill();
        s
    }
    #[inline]
    fn fill(&mut self) {
        let have = (16 + self.bits) as u32;
        let word = match self.data.get(self.pos..self.pos + 8) {
            Some(b) => u64::from_be_bytes(b.try_into().unwrap()),
            None => {
                let mut b = [0; 8];
                let rest = self.data.get(self.pos..).unwrap_or_default();
                b[..rest.len()].copy_from_slice(rest);
                u64::from_be_bytes(b)
            }
        };
        // Bits beyond the counted bytes are repeated by the next refill.
        self.value |= !word >> have;
        let bytes = (64 - have) / 8;
        self.pos += bytes as usize;
        self.bits += bytes as i32 * 8;
    }
    #[inline(always)]
    fn consume(&mut self, low: u32, width: u32) {
        let shift = width.leading_zeros() - 16;
        self.value = (self.value - ((low as u64) << 48)) << shift;
        self.range = width << shift;
        self.bits -= shift as i32;
        if self.bits < 0 {
            self.fill();
        }
    }
    /// Decode one of M - 1 values from cumulative Q15 probabilities followed
    /// by an adaptation counter.
    #[inline]
    pub fn read<const M: usize>(&mut self, cdf: &mut [u16; M]) -> usize {
        let n = M - 1;
        let value = (self.value >> 48) as u32;
        let scale = self.range >> 8;
        let mut top = self.range;
        let mut low = 0;
        let mut symbol = n - 1;
        for (i, &p) in cdf[..n - 1].iter().enumerate() {
            let cur = ((scale * ((32768 - p as u32) >> 6)) >> 1) + 4 * (n - i - 1) as u32;
            if value >= cur {
                low = cur;
                symbol = i;
                break;
            }
            top = cur;
        }
        self.consume(low, top - low);

        if self.update {
            Self::adapt(cdf, symbol);
        }
        symbol
    }
    #[inline]
    fn adapt<const M: usize>(cdf: &mut [u16; M], symbol: usize) {
        let n = M - 1;
        let count = cdf[n];
        let rate = 3 + (count > 15) as u32 + (count > 31) as u32 + n.ilog2().min(2);
        for (i, p) in cdf[..n - 1].iter_mut().enumerate() {
            *p = if i < symbol {
                *p - (*p >> rate)
            } else {
                *p + ((32768 - *p) >> rate)
            };
        }
        cdf[n] = count + (count < 32) as u16;
    }
    #[inline]
    pub fn flag(&mut self, cdf: &mut [u16; 3]) -> bool {
        let value = (self.value >> 48) as u32;
        let p = cdf[0];
        let cur = (((self.range >> 8) * ((32768 - p as u32) >> 6)) >> 1) + 4;
        let one = value < cur;
        let (low, width) = if one {
            (0, cur)
        } else {
            (cur, self.range - cur)
        };
        self.consume(low, width);
        if self.update {
            let count = cdf[2];
            let rate = 4 + (count > 15) as u32 + (count > 31) as u32;
            cdf[0] = if one {
                p - (p >> rate)
            } else {
                p + ((32768 - p) >> rate)
            };
            cdf[2] = count + (count < 32) as u16;
        }
        one
    }
    /// One equiprobable bit.
    #[inline]
    pub fn bit(&mut self) -> usize {
        let value = (self.value >> 48) as u32;
        let cur = (((self.range >> 8) << 8) >> 1) + 4;
        let one = value < cur;
        let (low, width) = if one {
            (0, cur)
        } else {
            (cur, self.range - cur)
        };
        self.consume(low, width);
        one as usize
    }
    pub fn literal(&mut self, n: usize) -> usize {
        (0..n).fold(0, |v, _| v << 1 | self.bit())
    }
    /// Number below n coded with a nearly uniform length.
    pub fn uniform(&mut self, n: usize) -> usize {
        let w = n.ilog2() as usize + 1;
        let m = (1 << w) - n;
        let v = self.literal(w - 1);
        if v < m { v } else { (v << 1) - m + self.bit() }
    }
    /// Whether decoding stayed inside the tile data.
    pub fn intact(&self) -> bool {
        self.pos as i64 * 8 - self.bits as i64 - 14 <= self.data.len() as i64 * 8
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn read_unsplit_dc(s: &mut Symbols<'_>) {
        assert_eq!(
            s.read(&mut [
                20137, 21547, 23078, 29566, 29837, 30261, 30524, 30892, 31724, 32768, 0
            ]),
            0
        );
        assert!(!s.flag(&mut [31671, 32768, 0]));
        assert_eq!(
            s.read(&mut [
                15588, 17027, 19338, 20218, 20682, 21110, 21825, 23244, 24189, 28165, 29093, 30466,
                32768, 0
            ]),
            0
        );
        assert_eq!(
            s.read(&mut [
                22631, 24152, 25378, 25661, 25986, 26520, 27055, 27923, 28244, 30059, 30941, 31961,
                32768, 0
            ]),
            0
        );
    }
    #[test]
    fn lossless_midgray_tile() {
        // libaom 64x64, 8-bit 4:2:0, lossless. One unsplit block,
        // DC predictors and a zero token for every 4x4 transform.
        let mut s = Symbols::new(&[0x32, 0x4c, 0x7f, 0x40], true);

        read_unsplit_dc(&mut s);
        for (p, n) in [(5892, 256), (9961, 128)] {
            let mut cdf = [p, 32768, 0];
            let mut same = cdf;
            for i in 0..n {
                // Both readers must adapt alike.
                if i % 2 == 0 {
                    assert!(s.flag(&mut cdf));
                    same = cdf;
                } else {
                    assert_eq!(s.read(&mut same), 1);
                    cdf = same;
                }
            }
            assert_eq!(cdf[2], 32);
        }
        assert_eq!(s.pos as i32 * 8 - s.bits, 25 + 15);
        assert!(s.intact());
        for _ in 0..40 {
            s.bit();
        }
        assert!(!s.intact());
    }

    #[test]
    fn counter_stays_saturated_and_cdf_adapts() {
        let mut cdf = [16384, 32768, 32];
        Symbols::adapt(&mut cdf, 1);
        assert_eq!(cdf, [16128, 32768, 32]);
        Symbols::adapt(&mut cdf, 0);
        assert_eq!(cdf, [16388, 32768, 32]);
    }
}
