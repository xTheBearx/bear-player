pub(crate) struct Bool<'a> {
    data: &'a [u8],
    pos: usize,
    range: u32,
    value: u32,
}
impl<'a> Bool<'a> {
    pub fn new(data: &'a [u8]) -> Option<Self> {
        Some(Self {
            data,
            pos: 8,
            range: 255,
            value: *data.first()? as u32,
        })
    }
    pub fn bit(&mut self, p: u8) -> Option<bool> {
        let cut = 1 + ((self.range - 1) * p as u32 >> 8);
        let yes = self.value >= cut;
        if yes {
            self.value -= cut;
            self.range -= cut
        } else {
            self.range = cut
        }
        while self.range < 128 {
            self.range *= 2;
            if self.pos >= self.data.len() * 8 + 8 {
                return None;
            }
            self.value = self.value * 2
                + ((self.data.get(self.pos / 8).copied().unwrap_or(0) >> (7 - self.pos % 8)) & 1)
                    as u32;
            self.pos += 1
        }
        Some(yes)
    }
    pub fn flag(&mut self) -> Option<bool> {
        self.bit(128)
    }
    pub fn take(&mut self, n: usize) -> Option<usize> {
        let mut x = 0;
        for _ in 0..n {
            x = x * 2 + self.flag()? as usize
        }
        Some(x)
    }
    pub fn signed(&mut self, n: usize) -> Option<i32> {
        let x = self.take(n)? as i32;
        Some(if self.flag()? { -x } else { x })
    }
    pub fn tree(&mut self, t: &[i8], p: &[u8]) -> Option<usize> {
        let mut i = 0;
        loop {
            let v = t[i + self.bit(p[i / 2])? as usize];
            if v <= 0 {
                return Some((-v) as usize);
            }
            i = v as usize
        }
    }
}
/// The same decoder over a window of 64 bits. Data past the end reads as zero,
/// and `intact` tells afterwards whether any was used.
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
        let cut = 1 + ((self.range - 1) * p as u32 >> 8);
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
        self.pos as i64 * 8 - self.bits as i64 <= self.data.len() as i64 * 8
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn readers_agree() {
        let data: Vec<u8> = (0..200u32).map(|i| (i * i * 37 + i * 11) as u8).collect();
        let mut a = Bool::new(&data).unwrap();
        let mut b = Reader::new(&data);
        for i in 0.. {
            let p = (i * 71 % 255 + 1) as u8;
            let Some(v) = a.bit(p) else { break };
            assert_eq!(v, b.bit(p));
        }
        assert!(b.intact() || !b.bit(255));
        while b.intact() {
            b.flag();
        }
        // Nothing but zeroes follows.
        b.take(100);
    }
}
