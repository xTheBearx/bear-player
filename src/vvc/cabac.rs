// Context-adaptive binary arithmetic decoding, H.266 9.3.4.3. The offset
// keeps `count` unread bits below its nine active bits, so renormalising
// only changes the count.
use super::context::*;
/// Two estimates of the probability of a one, which adapt at their own rates.
#[derive(Clone, Copy, Default)]
pub struct Context {
    fast: u16,
    slow: u16,
    rates: [u8; 2],
}
pub type Contexts = [Context; COUNT];
/// Contexts at the start of a slice. `kind` selects the table.
pub fn initial(kind: usize, qp: i32) -> Contexts {
    let mut list = [Context::default(); COUNT];
    for (c, &(start, shift)) in list.iter_mut().zip(&START[kind]) {
        let (slope, offset) = ((start >> 3) as i32 - 4, (start & 7) as i32 * 18 + 1);
        let v = (((slope * (qp.clamp(0, 63) - 16)) >> 1) + offset).clamp(1, 127) as u16;
        let first = (shift >> 2) + 2;
        *c = Context {
            fast: v << 3,
            slow: v << 7,
            rates: [first, (shift & 3) + 3 + first],
        }
    }
    list
}
#[derive(Clone)]
pub struct Cabac<'a> {
    data: &'a [u8],
    pos: usize,
    range: u32,
    count: u32,
    offset: u64,
    pub contexts: Contexts,
}
impl<'a> Cabac<'a> {
    pub fn new(data: &'a [u8], contexts: Contexts) -> Self {
        let mut c = Self {
            data,
            pos: 0,
            range: 510,
            count: 0,
            offset: 0,
            contexts,
        };
        c.restart(0);
        c
    }
    /// Start again at a byte position, as for a new tile.
    pub fn restart(&mut self, pos: usize) {
        self.pos = pos;
        self.range = 510;
        let first = self.byte() as u64;
        self.offset = first << 8 | self.byte() as u64;
        self.count = 7;
        // No encoder writes an offset beyond the range.
        self.offset = self.offset.min((510 << 7) - 1);
    }
    fn byte(&mut self) -> u8 {
        let v = self.data.get(self.pos).copied().unwrap_or(0);
        self.pos += 1;
        v
    }
    /// Data ran out some time ago. Reading past the end gives zeros.
    pub fn exhausted(&self) -> bool {
        self.pos > self.data.len() + 8
    }
    /// First byte after the arithmetic codeword ended by a terminating bin.
    pub fn position(&self) -> usize {
        self.pos - self.count as usize / 8
    }
    #[inline(always)]
    fn fill(&mut self) {
        if self.count < 8 {
            self.refill()
        }
    }
    #[inline]
    fn refill(&mut self) {
        if let Some(b) = self.data.get(self.pos..self.pos + 4) {
            let v = u32::from_be_bytes(b.try_into().unwrap());
            self.offset = self.offset << 32 | v as u64;
            self.pos += 4;
            self.count += 32
        } else {
            self.offset = self.offset << 8 | self.byte() as u64;
            self.count += 8
        }
    }
    #[inline(always)]
    pub fn bin(&mut self, context: usize) -> bool {
        self.fill();
        let c = &mut self.contexts[context];
        let p = c.slow as u32 + 16 * c.fast as u32;
        let likely = p >> 14 != 0;
        let unlikely = if likely { 32767 - p } else { p };
        let low = (((self.range >> 5) * (unlikely >> 9)) >> 1) + 4;
        self.range -= low;
        let limit = (self.range as u64) << self.count;
        let v = if self.offset < limit {
            let shift = (self.range < 256) as u32;
            self.range <<= shift;
            self.count -= shift;
            likely
        } else {
            self.offset -= limit;
            let shift = low.leading_zeros() - 23;
            self.range = low << shift;
            self.count -= shift;
            !likely
        };
        let [a, b] = c.rates;
        let one = (v as u16).wrapping_neg();
        c.fast = c.fast - (c.fast >> a) + ((1023 & one) >> a);
        c.slow = c.slow - (c.slow >> b) + ((16383 & one) >> b);
        v
    }
    #[inline(always)]
    pub fn bypass(&mut self) -> bool {
        self.fill();
        self.count -= 1;
        let limit = (self.range as u64) << self.count;
        let v = self.offset >= limit;
        if v {
            self.offset -= limit
        }
        v
    }
    /// Up to 32 equiprobable bits.
    #[inline]
    pub fn raw(&mut self, mut n: usize) -> u32 {
        let mut v = 0u32;
        while n > 0 {
            self.fill();
            let part = n.min(8) as u32;
            self.count -= part;
            // The quotient has `part` bits because the offset is below the range.
            let limit = (self.range as u64) << self.count;
            let q = (self.offset / limit) as u32;
            self.offset -= q as u64 * limit;
            v = v << part | q;
            n -= part as usize
        }
        v
    }
    pub fn terminate(&mut self) -> bool {
        self.fill();
        self.range -= 2;
        let limit = (self.range as u64) << self.count;
        if self.offset >= limit {
            return true;
        }
        let shift = (self.range < 256) as u32;
        self.range <<= shift;
        self.count -= shift;
        false
    }
    /// Unary code of at most `max` bins, with a context for every bin.
    #[inline]
    pub fn unary(&mut self, max: usize, context: impl Fn(usize) -> usize) -> usize {
        let mut n = 0;
        while n < max && self.bin(context(n)) {
            n += 1
        }
        n
    }
    /// Unary code of equiprobable bins.
    #[inline]
    pub fn count(&mut self, max: usize) -> usize {
        let mut n = 0;
        while n < max && self.bypass() {
            n += 1
        }
        n
    }
    /// Unary code whose first bin alone has a context.
    pub fn index(&mut self, max: usize, context: usize) -> usize {
        if max > 0 && self.bin(context) {
            1 + self.count(max - 1)
        } else {
            0
        }
    }
    /// Truncated binary code of a value up to `max`.
    pub fn truncated(&mut self, max: usize) -> usize {
        let n = max + 1;
        let k = n.ilog2() as usize;
        let short = (2 << k) - n;
        let v = self.raw(k) as usize;
        if v < short {
            v
        } else {
            (v << 1 | self.bypass() as usize) - short
        }
    }
    /// Exponential Golomb code of order `k`.
    pub fn golomb(&mut self, mut k: usize) -> Option<usize> {
        let mut v = 0;
        while self.bypass() {
            v += 1 << k;
            k += 1;
            if k > 24 {
                return None;
            }
        }
        Some(v + self.raw(k) as usize)
    }
    /// Exponential Golomb code with a longest prefix, after which the rest
    /// has a fixed length.
    #[inline]
    pub fn limited(&mut self, k: usize, prefix: usize, length: usize) -> u32 {
        let n = self.count(prefix);
        let bits = if n == prefix { length } else { n + k };
        (((1 << n) - 1) << k) + self.raw(bits)
    }
}
#[test]
fn rates_and_states() {
    let c = initial(2, 32);
    assert!(c.iter().all(|c| c.fast < 1024 && c.slow < 16384));
    assert!(c.iter().all(|c| c.rates[0] < c.rates[1]));
}
#[test]
fn plain_bins() {
    // With the largest range the bins of a zero offset are zeros.
    let mut c = Cabac::new(&[0; 16], initial(0, 30));
    assert_eq!(c.raw(20), 0);
    assert!(!c.bypass());
    assert_eq!(c.truncated(4), 0);
    assert_eq!(c.limited(1, 15, 17), 0);
}
