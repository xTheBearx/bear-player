//! Huffman code tables from a stream or from the fixed HuffYUV codebook.
use super::*;

/// Codes of one plane. Longer codes come first in the order of values.
pub(super) struct Codes {
    /// Value and length of short codes.
    quick: Vec<(u16, u8)>,
    /// For each length the first code, the place of its value and the count.
    ranges: [(u32, u32, u32); 33],
    values: Vec<u16>,
    /// Code, length and value where the codes follow no order.
    others: Vec<(u32, usize, u16)>,
}
const QUICK: usize = 12;
impl Codes {
    fn new(lengths: &[u8]) -> Option<Self> {
        let mut c = Self {
            quick: vec![(0, 0); 1 << QUICK],
            ranges: [(0, 0, 0); 33],
            values: vec![],
            others: vec![],
        };
        let mut code = 0u32;
        for n in (1..=32).rev() {
            let place = c.values.len() as u32;
            let first = code;
            for (v, _) in lengths.iter().enumerate().filter(|(_, l)| **l == n) {
                if n as usize <= QUICK {
                    let at = (code as usize) << (QUICK - n as usize);
                    let all = 1 << (QUICK - n as usize);
                    c.quick.get_mut(at..at + all)?.fill((v as u16, n))
                }
                c.values.push(v as u16);
                code = code.wrapping_add(1)
            }
            c.ranges[n as usize] = (first, place, c.values.len() as u32 - place);
            if code & 1 != 0 {
                return None;
            }
            code >>= 1
        }
        Some(c)
    }
    /// The codes of files that contain none.
    fn fixed(lengths: &[u8], codes: &[u8; 256]) -> Self {
        let mut c = Self {
            quick: vec![(0, 0); 1 << QUICK],
            ranges: [(0, 0, 0); 33],
            values: vec![],
            others: vec![],
        };
        for (v, (&n, &code)) in lengths.iter().zip(codes).enumerate() {
            if n as usize <= QUICK {
                let free = QUICK - n as usize;
                let at = (code as usize) << free;
                c.quick[at..at + (1 << free)].fill((v as u16, n))
            } else {
                c.others.push((code as u32, n as usize, v as u16))
            }
        }
        c
    }
    pub(super) fn read(b: &mut Bits, n: usize) -> Option<Self> {
        let mut lengths = Vec::with_capacity(n);
        while lengths.len() < n {
            let mut count = b.read(3)?;
            let v = b.read(5)? as u8;
            if count == 0 {
                count = b.read(8)?
            }
            if count == 0 || lengths.len() + count > n {
                return None;
            }
            lengths.resize(lengths.len() + count, v)
        }
        Self::new(&lengths)
    }
    #[inline(always)]
    pub(super) fn next(&self, b: &mut Bits) -> Option<u16> {
        let word = b.peek();
        let (v, n) = self.quick[(word >> (64 - QUICK)) as usize];
        if n > 0 {
            b.skip(n as usize)?;
            return Some(v);
        }
        for n in QUICK + 1..=32 {
            let code = (word >> (64 - n)) as u32;
            let (first, place, count) = self.ranges[n];
            if code.wrapping_sub(first) < count {
                b.skip(n)?;
                return Some(self.values[(place + code - first) as usize]);
            }
        }
        let mut others = self.others.iter();
        let &(_, n, v) = others.find(|o| (word >> (64 - o.1)) as u32 == o.0)?;
        b.skip(n)?;
        Some(v)
    }
}

impl Codes {
    pub(super) fn legacy(rgb: bool) -> Vec<Self> {
        let lengths = |mut b: &[u8]| {
            let mut out = vec![];
            while out.len() < 256 {
                let (v, mut n) = (b[0] & 31, b[0] as usize >> 5);
                b = &b[1..];
                if n == 0 {
                    n = b[0] as usize;
                    b = &b[1..]
                }
                out.resize(out.len() + n, v)
            }
            out
        };
        let luma = Codes::fixed(&lengths(&LUMA_LENGTHS), &LUMA);
        let chroma = Codes::fixed(&lengths(&CHROMA_LENGTHS), &CHROMA);
        if rgb {
            let more = Codes::fixed(&lengths(&LUMA_LENGTHS), &LUMA);
            let last = Codes::fixed(&lengths(&LUMA_LENGTHS), &LUMA);
            vec![luma, more, last]
        } else {
            let last = Codes::fixed(&lengths(&CHROMA_LENGTHS), &CHROMA);
            vec![luma, chroma, last]
        }
    }
}
impl Decoder {
    /// Read the codes of all planes. Returns how many bytes they take.
    pub(super) fn tables(&mut self, data: &[u8]) -> Option<usize> {
        let mut b = Bits::new(data);
        let count = match self.order {
            Order::Planes => 1 + 2 * self.chroma as usize + self.alpha as usize,
            _ => 3,
        };
        let n = 1 << self.depth.min(14);
        let codes = (0..count).map(|_| Codes::read(&mut b, n));
        self.codes = codes.collect::<Option<_>>()?;
        Some(b.pos.div_ceil(8))
    }
}
// Codes of the first version, which are not in the file. Lengths come as
// runs: a count in the upper three bits, or in the next byte if that is zero.
const LUMA_LENGTHS: [u8; 42] = [
    34, 36, 35, 69, 135, 232, 9, 16, 10, 24, 11, 23, 12, 16, 13, 10, 14, 8, 15, 8, 16, 8, 17, 20,
    16, 10, 207, 206, 205, 236, 11, 8, 10, 21, 9, 23, 8, 8, 199, 70, 69, 68,
];
const CHROMA_LENGTHS: [u8; 59] = [
    66, 36, 37, 38, 39, 40, 41, 75, 76, 77, 110, 239, 144, 81, 82, 83, 84, 85, 118, 183, 56, 57,
    88, 89, 56, 89, 154, 57, 58, 57, 26, 141, 57, 56, 58, 57, 58, 57, 184, 119, 214, 245, 116, 83,
    82, 49, 80, 79, 78, 77, 44, 75, 41, 40, 39, 38, 37, 36, 34,
];
const LUMA: [u8; 256] = [
    3, 9, 5, 12, 10, 35, 32, 29, 27, 50, 48, 45, 44, 41, 39, 37, 73, 70, 68, 65, 64, 61, 58, 56,
    53, 50, 49, 46, 44, 41, 38, 36, 68, 65, 63, 61, 58, 55, 53, 51, 48, 46, 45, 43, 41, 39, 38, 36,
    35, 33, 32, 30, 29, 27, 26, 25, 48, 47, 46, 44, 43, 41, 40, 39, 37, 36, 35, 34, 32, 31, 30, 28,
    27, 26, 24, 23, 22, 20, 19, 37, 35, 34, 33, 31, 30, 29, 27, 26, 24, 23, 21, 20, 18, 17, 15, 29,
    27, 26, 24, 22, 21, 19, 17, 16, 14, 26, 25, 23, 21, 19, 18, 16, 15, 27, 25, 23, 21, 19, 17, 16,
    14, 26, 25, 23, 21, 18, 17, 14, 12, 17, 19, 13, 4, 9, 2, 11, 1, 7, 8, 0, 16, 3, 14, 6, 12, 10,
    5, 15, 18, 11, 10, 13, 15, 16, 19, 20, 22, 24, 27, 15, 18, 20, 22, 24, 26, 14, 17, 20, 22, 24,
    27, 15, 18, 20, 23, 25, 28, 16, 19, 22, 25, 28, 32, 36, 21, 25, 29, 33, 38, 42, 45, 49, 28, 31,
    34, 37, 40, 42, 44, 47, 49, 50, 52, 54, 56, 57, 59, 60, 62, 64, 66, 67, 69, 35, 37, 39, 40, 42,
    43, 45, 47, 48, 51, 52, 54, 55, 57, 59, 60, 62, 63, 66, 67, 69, 71, 72, 38, 40, 42, 43, 46, 47,
    49, 51, 26, 28, 30, 31, 33, 34, 18, 19, 11, 13, 7, 8,
];
const CHROMA: [u8; 256] = [
    3, 1, 2, 2, 2, 2, 3, 3, 7, 5, 7, 5, 8, 6, 11, 9, 7, 13, 11, 10, 9, 8, 7, 5, 9, 7, 6, 4, 7, 5,
    8, 7, 11, 8, 13, 11, 19, 15, 22, 23, 20, 33, 32, 28, 27, 29, 51, 77, 43, 45, 76, 81, 46, 82,
    75, 55, 56, 144, 58, 80, 60, 74, 147, 63, 143, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76,
    77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 27, 30, 21, 22, 17, 14, 5, 6, 100,
    54, 47, 50, 51, 53, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 4, 117, 118, 92, 94, 121,
    122, 3, 124, 103, 2, 1, 0, 129, 130, 131, 120, 119, 126, 125, 136, 137, 138, 139, 140, 141,
    142, 134, 135, 132, 133, 104, 64, 101, 62, 57, 102, 95, 93, 59, 61, 28, 97, 96, 52, 49, 48, 29,
    32, 25, 24, 46, 23, 98, 45, 44, 43, 20, 42, 41, 19, 18, 99, 40, 15, 39, 38, 16, 13, 12, 11, 37,
    10, 9, 8, 36, 7, 128, 127, 105, 123, 116, 35, 34, 33, 145, 31, 79, 42, 146, 78, 26, 83, 48, 49,
    50, 44, 47, 26, 31, 30, 18, 17, 19, 21, 24, 25, 13, 14, 16, 17, 18, 20, 21, 12, 14, 15, 9, 10,
    6, 9, 6, 5, 8, 6, 12, 8, 10, 7, 9, 6, 4, 6, 2, 2, 3, 3, 3, 3, 2,
];
