//! Boolean decoder of VP8 (RFC 6386 section 7) and VP9 (section 9.2).

/// Reads over a window of 64 bits. Data past the end reads as zero, and
/// `intact` tells afterwards whether any was used.
#[derive(Clone)]
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    range: u32,
    /// The compared value is in the top 8 bits.
    value: u64,
    /// Valid bits below those, refilled when negative.
    bits: i32,
}
impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        let mut r = Self {
            data,
            pos: 0,
            range: 255,
            value: 0,
            bits: -8,
        };
        r.fill();
        r
    }
    #[inline]
    fn fill(&mut self) {
        let have = (8 + self.bits) as u32;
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
        self.value |= word >> have;
        let bytes = (64 - have) / 8;
        self.pos += bytes as usize;
        self.bits += bytes as i32 * 8;
    }
    /// Read a bit that is zero with a probability of p / 256.
    #[inline(always)]
    pub fn bit(&mut self, p: u8) -> bool {
        let cut = 1 + (((self.range - 1) * p as u32) >> 8);
        let high = (cut as u64) << 56;
        let one = self.value >= high;
        if one {
            self.value -= high;
            self.range -= cut;
        } else {
            self.range = cut;
        }
        let shift = self.range.leading_zeros() - 24;
        self.range <<= shift;
        self.value <<= shift;
        self.bits -= shift as i32;
        if self.bits < 0 {
            self.fill();
        }
        one
    }
    #[inline]
    pub fn flag(&mut self) -> bool {
        self.bit(128)
    }
    pub fn take(&mut self, n: usize) -> usize {
        (0..n).fold(0, |v, _| v * 2 + self.flag() as usize)
    }
    /// Read a magnitude of n bits and a sign.
    pub fn signed(&mut self, n: usize) -> i32 {
        let v = self.take(n) as i32;
        if self.flag() { -v } else { v }
    }
    /// Walk a tree whose leaves are negated values or zero.
    #[inline]
    pub fn tree(&mut self, t: &[i8], p: &[u8]) -> usize {
        let mut i = 0;
        loop {
            let v = t[i + self.bit(p[i / 2]) as usize];
            if v <= 0 {
                return -v as usize;
            }
            i = v as usize;
        }
    }
    /// Whether all bits read were part of the data.
    pub fn intact(&self) -> bool {
        // The last byte compared may lie behind the data.
        self.pos as i64 * 8 - self.bits as i64 <= self.data.len() as i64 * 8 + 8
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn carry(out: &mut [u8]) {
        for v in out.iter_mut().rev() {
            *v = v.wrapping_add(1);
            if *v != 0 {
                break;
            }
        }
    }
    fn add_bit(bottom: u32, cut: u32, out: &mut [u8]) -> u32 {
        let (sum, over) = bottom.overflowing_add(cut);
        if over {
            carry(out);
        }
        sum
    }
    /// The encoder of RFC 6386 section 7.3, with a number as its output.
    fn encode(bits: &[(bool, u8)]) -> Vec<u8> {
        let (mut out, mut range, mut bottom, mut left) = (vec![], 255u32, 0u32, 24);
        let end = [(false, 128); 32];
        for &(bit, p) in bits.iter().chain(&end) {
            let cut = 1 + (((range - 1) * p as u32) >> 8);
            if bit {
                bottom = add_bit(bottom, cut, &mut out);
                range -= cut;
            } else {
                range = cut;
            }
            while range < 128 {
                range *= 2;
                if bottom >> 31 == 1 {
                    carry(&mut out);
                }
                bottom <<= 1;
                left -= 1;
                if left == 0 {
                    out.push((bottom >> 24) as u8);
                    bottom &= 0xffffff;
                    left = 8;
                }
            }
        }
        out
    }
    #[test]
    fn reads_what_was_written() {
        let bits: Vec<_> = (0..5000u32)
            .map(|i| {
                let n = i.wrapping_mul(2654435761) >> 7;
                (n & 255 > n >> 8 & 255, ((n >> 8 & 255) as u8).max(1))
            })
            .collect();
        let data = encode(&bits);
        let mut r = Reader::new(&data);
        for (i, &(bit, p)) in bits.iter().enumerate() {
            assert_eq!(r.bit(p), bit, "bit {i}");
        }
        assert!(r.intact());
        let mut r = Reader::new(&data[..data.len() / 2]);
        for &(_, p) in &bits {
            r.bit(p);
        }
        assert!(!r.intact());
    }
}
