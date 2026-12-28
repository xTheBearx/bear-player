// Prefix codes and number formats of DTS on top of the shared bit reader.
use crate::bits::Bits;
use std::sync::LazyLock;
/// Codes of up to nine bits resolve in one step.
pub struct Book {
    short: Vec<(i16, u8)>,
    /// First 32 bits, length and value of every code in ascending order.
    codes: Vec<(u32, u8, i16)>,
}
const SHORT: u32 = 9;
impl Book {
    fn new(line: &str) -> Self {
        let mut codes = vec![];
        let mut next = 0u64;
        for pair in line.split_whitespace() {
            let (value, n) = pair.split_once(':').unwrap();
            let n: u8 = n.parse().unwrap();
            codes.push((next as u32, n, value.parse().unwrap()));
            next += 1 << (32 - n)
        }
        let mut short = vec![(0, 0); 1 << SHORT];
        for &(first, n, value) in codes.iter().filter(|c| c.1 as u32 <= SHORT) {
            let from = (first >> (32 - SHORT)) as usize;
            short[from..from + (1 << (SHORT - n as u32))].fill((value, n))
        }
        Self { short, codes }
    }
    /// Value and length of the code at the top of a word.
    pub fn find(&self, word: u32) -> (i32, usize) {
        let (value, n) = self.short[(word >> (32 - SHORT)) as usize];
        if n > 0 {
            return (value as i32, n as usize);
        }
        let i = self.codes.partition_point(|c| c.0 <= word) - 1;
        let (_, n, value) = self.codes[i];
        (value as i32, n as usize)
    }
}
/// Samples by quantizer and selection, then allocations, scales, transients.
static BOOKS: LazyLock<Vec<Book>> =
    LazyLock::new(|| include_str!("codes.txt").lines().map(Book::new).collect());
/// Selections of a prefix code for each of the ten smallest quantizers.
pub const SELECTIONS: [usize; 10] = [1, 3, 3, 3, 3, 7, 7, 7, 7, 7];
pub fn samples(quantizer: usize, selection: usize) -> &'static Book {
    let before: usize = SELECTIONS[..quantizer].iter().sum();
    &BOOKS[before + selection]
}
pub fn allocations(selection: usize) -> &'static Book {
    &BOOKS[48 + selection]
}
pub fn scales(selection: usize) -> &'static Book {
    &BOOKS[53 + selection]
}
pub fn transients(selection: usize) -> &'static Book {
    &BOOKS[58 + selection]
}
/// Prefix codes of the low bit rate extension.
pub fn express(index: usize) -> &'static Book {
    &BOOKS[62 + index]
}
impl Bits<'_> {
    /// At least 57 of the next bits. Zeros follow the end of the data.
    #[inline]
    fn window(&self) -> u64 {
        let start = self.pos / 8;
        let word = match self.data.get(start..start + 8) {
            Some(b) => u64::from_be_bytes(b.try_into().unwrap()),
            None => {
                let rest = self.data.get(start..).unwrap_or_default();
                let mut b = [0; 8];
                b[..rest.len()].copy_from_slice(rest);
                u64::from_be_bytes(b)
            }
        };
        word << (self.pos % 8)
    }
    #[inline]
    pub fn number(&mut self, n: usize) -> Option<i32> {
        self.get(n).map(|v| v as i32)
    }
    /// Two's complement.
    #[inline]
    pub fn signed(&mut self, n: usize) -> Option<i32> {
        let v = self.get(n)? as u32;
        Some(if n == 0 {
            0
        } else {
            (v << (32 - n)) as i32 >> (32 - n)
        })
    }
    /// The sign is in the lowest bit.
    #[inline]
    pub fn folded(&mut self, n: usize) -> Option<i32> {
        self.get(n).map(|v| unfold(v as u32))
    }
    #[inline]
    pub fn prefix(&mut self, book: &Book) -> Option<i32> {
        let (value, n) = book.find((self.window() >> 32) as u32);
        self.skip(n)?;
        Some(value)
    }
    /// Zeros up to a one, then `k` more bits.
    #[inline]
    pub fn rice(&mut self, k: usize) -> Option<i32> {
        let w = self.window();
        let zeros = w.leading_zeros() as usize;
        if zeros + 1 + k <= 57 {
            self.skip(zeros + 1 + k)?;
            let low = if k == 0 {
                0
            } else {
                w << (zeros + 1) >> (64 - k)
            };
            return Some(unfold(((zeros as u64) << k | low) as u32));
        }
        let mut high = 0u32;
        while self.get(1)? == 0 {
            high = high.checked_add(1)?
        }
        let low = self.get(k)? as u32;
        Some(unfold(high.checked_shl(k as u32).unwrap_or(0) | low))
    }
    pub fn seek(&mut self, pos: usize) -> Option<()> {
        self.pos = pos;
        (pos <= self.end).then_some(())
    }
    pub fn align(&mut self, bits: usize) -> Option<()> {
        self.seek(self.pos.next_multiple_of(bits))
    }
    /// CRC-16 of whole bytes, which includes the stored value.
    pub fn intact(&self, from: usize, to: usize) -> Option<()> {
        let b = self.data.get(from / 8..to / 8)?;
        (to <= self.end && crc(b) == 0).then_some(())
    }
}
fn unfold(v: u32) -> i32 {
    (v >> 1) as i32 ^ -((v & 1) as i32)
}
/// CCITT polynomial, starting with ones.
pub fn crc(b: &[u8]) -> u16 {
    static TABLE: LazyLock<[u16; 256]> = LazyLock::new(|| {
        std::array::from_fn(|i| {
            (0..8).fold((i as u16) << 8, |c, _| {
                c << 1 ^ if c >> 15 != 0 { 0x1021 } else { 0 }
            })
        })
    });
    b.iter().fold(0xffff, |c, &v| {
        c << 8 ^ TABLE[(c >> 8) as usize ^ v as usize]
    })
}
#[test]
fn numbers_and_codes() {
    let mut b = Bits::new(&[0b0001_0110, 0b1000_0000, 0, 0, 0, 0, 0, 0, 0, 0x40]);
    assert_eq!(b.rice(2), Some(-7));
    assert_eq!(b.signed(2), Some(-2));
    b.pos = 9;
    assert_eq!(b.rice(1), Some(unfold(64 << 1)));
    assert_eq!(BOOKS.len(), 78);
    assert_eq!(samples(9, 6).codes.len(), 129);
    assert_eq!(allocations(4).codes.len(), 12);
    assert_eq!(scales(0).codes.len(), 129);
    assert_eq!(transients(3).codes.len(), 4);
    for book in BOOKS.iter() {
        for &(first, n, value) in &book.codes {
            assert_eq!(book.find(first), (value as i32, n as usize));
            let last = first | (u32::MAX >> n);
            assert_eq!(book.find(last), (value as i32, n as usize));
        }
    }
    assert_eq!(crc(b"123456789"), 0x29b1);
}
