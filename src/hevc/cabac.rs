// Context-adaptive binary arithmetic decoding, H.265 9.3.4.3. The offset
// keeps `count` unread bits below its nine active bits, so renormalising
// only changes the count.
use super::context::*;
#[derive(Clone)]
pub struct Cabac<'a> {
    data: &'a [u8],
    pos: usize,
    range: u32,
    count: u32,
    offset: u64,
    pub contexts: [u8; COUNT],
    /// Rice parameter history of the range extensions.
    pub rice: [u8; 4],
}
impl<'a> Cabac<'a> {
    pub fn new(data: &'a [u8], contexts: [u8; COUNT], rice: [u8; 4]) -> Self {
        let mut c = Self {
            data,
            pos: 0,
            range: 510,
            count: 0,
            offset: 0,
            contexts,
            rice,
        };
        c.restart(0);
        c
    }
    /// Start again at a byte position, as after PCM samples.
    pub fn restart(&mut self, pos: usize) {
        self.pos = pos;
        self.range = 510;
        self.offset = 0;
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
    pub fn data(&self) -> &'a [u8] {
        self.data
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
        let state = self.contexts[context] as usize & 127;
        let low = RANGE[state >> 1][(self.range >> 6) as usize & 3] as u32;
        self.range -= low;
        let limit = (self.range as u64) << self.count;
        if self.offset < limit {
            let shift = (self.range < 256) as u32;
            self.range <<= shift;
            self.count -= shift;
            self.contexts[context] = LIKELY[state];
            state & 1 != 0
        } else {
            self.offset -= limit;
            let shift = low.leading_zeros() - 23;
            self.range = low << shift;
            self.count -= shift;
            self.contexts[context] = UNLIKELY[state];
            state & 1 == 0
        }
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
    /// Bypass bins are read with a range of 256, which makes them plain bits.
    pub fn align(&mut self) {
        self.range = 256;
        self.offset = self.offset.min((256 << self.count) - 1)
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
}
// Rows run from the most to the least skewed state.
static RANGE: [[u8; 4]; 64] = [
    [2, 2, 2, 2],
    [6, 7, 8, 9],
    [6, 7, 9, 10],
    [6, 8, 9, 11],
    [7, 8, 10, 11],
    [7, 9, 10, 12],
    [7, 9, 11, 12],
    [8, 9, 11, 13],
    [8, 10, 12, 14],
    [9, 11, 12, 14],
    [9, 11, 13, 15],
    [10, 12, 14, 16],
    [10, 12, 15, 17],
    [11, 13, 15, 18],
    [11, 14, 16, 19],
    [12, 14, 17, 20],
    [12, 15, 18, 21],
    [13, 16, 19, 22],
    [14, 17, 20, 23],
    [14, 18, 21, 24],
    [15, 19, 22, 25],
    [16, 20, 23, 27],
    [17, 21, 25, 28],
    [18, 22, 26, 30],
    [19, 23, 27, 31],
    [20, 24, 29, 33],
    [21, 26, 30, 35],
    [22, 27, 32, 37],
    [23, 28, 33, 39],
    [24, 30, 35, 41],
    [26, 31, 37, 43],
    [27, 33, 39, 45],
    [29, 35, 41, 48],
    [30, 37, 43, 50],
    [32, 39, 46, 53],
    [33, 41, 48, 56],
    [35, 43, 51, 59],
    [37, 45, 54, 62],
    [39, 48, 56, 65],
    [41, 50, 59, 69],
    [43, 53, 63, 72],
    [46, 56, 66, 76],
    [48, 59, 69, 80],
    [51, 62, 73, 85],
    [53, 65, 77, 89],
    [56, 69, 81, 94],
    [59, 72, 86, 99],
    [62, 76, 90, 104],
    [66, 80, 95, 110],
    [69, 85, 100, 116],
    [73, 89, 105, 122],
    [77, 94, 111, 128],
    [81, 99, 117, 135],
    [85, 104, 123, 142],
    [90, 110, 130, 150],
    [95, 116, 137, 158],
    [100, 122, 144, 166],
    [105, 128, 152, 175],
    [111, 135, 160, 185],
    [116, 142, 169, 195],
    [123, 150, 178, 205],
    [128, 158, 187, 216],
    [128, 167, 197, 227],
    [128, 176, 208, 240],
];
static LIKELY: [u8; 128] = [
    0, 1, 2, 3, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
    25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48,
    49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72,
    73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96,
    97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115,
    116, 117, 118, 119, 120, 121, 122, 123, 124, 125,
];
static UNLIKELY: [u8; 128] = [
    0, 1, 50, 51, 50, 51, 52, 53, 52, 53, 52, 53, 54, 55, 54, 55, 54, 55, 56, 57, 56, 57, 56, 57,
    58, 59, 58, 59, 60, 61, 60, 61, 60, 61, 62, 63, 62, 63, 64, 65, 66, 67, 66, 67, 66, 67, 68, 69,
    68, 69, 70, 71, 72, 73, 72, 73, 74, 75, 74, 75, 76, 77, 78, 79, 78, 79, 80, 81, 82, 83, 82, 83,
    84, 85, 84, 85, 88, 89, 88, 89, 90, 91, 90, 91, 94, 95, 94, 95, 96, 97, 96, 97, 100, 101, 100,
    101, 102, 103, 104, 105, 104, 105, 108, 109, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117,
    118, 119, 118, 119, 122, 123, 122, 123, 124, 125, 126, 127, 127, 126,
];
