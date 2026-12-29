// A leading one preserves the length of each prefix, including leading zeroes.
use std::sync::LazyLock;
type Node = [i32; 2];
static BOOKS: LazyLock<Vec<Vec<Node>>> = LazyLock::new(|| {
    include_str!("vlc.txt")
        .lines()
        .chain(include_str!("wmv_vlc.txt").lines())
        .chain(include_str!("wma_vlc.txt").lines())
        .chain(include_str!("vc1_vlc.txt").lines())
        .chain(include_str!("wmapro_vlc.txt").lines())
        .chain(include_str!("mpeg4_vlc.txt").lines())
        .map(|line| {
            let mut t = vec![[0; 2]];
            for pair in line.split_whitespace() {
                let (a, b) = pair.split_once(':').unwrap();
                let code = u32::from_str_radix(a, 16).unwrap();
                let value = i32::from_str_radix(b, 16).unwrap();
                let mut i = 0;
                for j in (0..code.ilog2()).rev() {
                    let side = ((code >> j) & 1) as usize;
                    if j == 0 {
                        assert_eq!(t[i][side], 0);
                        t[i][side] = -1 - value;
                        break;
                    }
                    if t[i][side] == 0 {
                        t[i][side] = t.len() as i32;
                        t.push([0; 2])
                    }
                    i = t[i][side] as usize
                }
            }
            t
        })
        .collect()
});
#[derive(Clone)]
pub struct Bits<'a> {
    pub data: &'a [u8],
    pub pos: usize,
    pub end: usize,
}
impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            end: data.len() * 8,
        }
    }
    pub fn get(&mut self, n: usize) -> Option<usize> {
        if n > 32 || self.pos + n > self.end {
            return None;
        }
        let start = self.pos / 8;
        // Five bytes always cover 32 bits at any alignment.
        let word = match self.data.get(start..start + 8) {
            Some(b) => u64::from_be_bytes(b.try_into().unwrap()),
            None => {
                let rest = self.data.get(start..).unwrap_or_default();
                let mut b = [0; 8];
                b[..rest.len()].copy_from_slice(rest);
                u64::from_be_bytes(b)
            }
        };
        let v = if n == 0 {
            0
        } else {
            (word << (self.pos % 8) >> (64 - n)) as usize
        };
        self.pos += n;
        Some(v)
    }
    /// Up to 24 bits without consuming them. Zeros follow the end.
    #[inline]
    pub fn peek(&self, n: usize) -> usize {
        let mut v = 0;
        for i in 0..4 {
            v = v << 8 | self.data.get(self.pos / 8 + i).copied().unwrap_or(0) as usize
        }
        v >> (32 - n - self.pos % 8) & ((1 << n) - 1)
    }
    pub fn flag(&mut self) -> Option<bool> {
        Some(self.get(1)? != 0)
    }
    pub fn skip(&mut self, n: usize) -> Option<()> {
        self.pos = self.pos.checked_add(n)?;
        (self.pos <= self.end).then_some(())
    }
    pub fn code(&mut self, book: usize) -> Option<usize> {
        let t = BOOKS.get(book)?;
        let mut i = 0;
        loop {
            let v = t[i][self.get(1)?];
            if v == 0 {
                return None;
            }
            if v < 0 {
                return Some((-1 - v) as usize);
            }
            i = v as usize
        }
    }
}

/// Prefix codes. Those of up to ten bits resolve with one step.
pub struct Lookup {
    long: Long,
    short: Vec<(u32, u8)>,
}
enum Long {
    Book(usize),
    Codes(&'static [u32]),
}
impl Long {
    fn read(&self, b: &mut Bits) -> Option<usize> {
        let codes = match self {
            Self::Book(n) => return b.code(*n),
            Self::Codes(c) => c,
        };
        let mut prefix = 1;
        for _ in 0..24 {
            prefix = prefix * 2 + b.get(1)? as u32;
            if let Some(i) = codes.iter().position(|&c| c == prefix) {
                return Some(i);
            }
        }
        None
    }
}
impl Lookup {
    const SIZE: usize = 10;
    fn new(long: Long) -> Self {
        let short = (0..1 << Self::SIZE)
            .map(|i: u16| {
                let word = (i << (16 - Self::SIZE)).to_be_bytes();
                let mut b = Bits::new(&word);
                b.end = Self::SIZE;
                long.read(&mut b)
                    .map_or((0, 0), |v| (v as u32, b.pos as u8))
            })
            .collect();
        Self { long, short }
    }
    pub fn book(n: usize) -> Self {
        Self::new(Long::Book(n))
    }
    /// Codes with a leading one in front. Their position is their value.
    pub fn codes(codes: &'static [u32]) -> Self {
        Self::new(Long::Codes(codes))
    }
    #[inline]
    pub fn read(&self, b: &mut Bits) -> Option<usize> {
        let (value, len) = self.short[b.peek(Self::SIZE)];
        if len == 0 {
            return self.long.read(b);
        }
        b.skip(len as usize)?;
        Some(value as usize)
    }
}

/// Writes the same fields again, for headers made here.
#[derive(Default)]
pub(crate) struct Writer {
    pub data: Vec<u8>,
    /// Free bits of the last byte.
    free: usize,
}
impl Writer {
    pub fn put(&mut self, n: usize, v: usize) -> &mut Self {
        for i in (0..n).rev() {
            if self.free == 0 {
                self.data.push(0);
                self.free = 8
            }
            self.free -= 1;
            if let Some(b) = self.data.last_mut() {
                *b |= ((v >> i & 1) as u8) << self.free
            }
        }
        self
    }
    pub fn flag(&mut self, v: bool) -> &mut Self {
        self.put(1, v as usize)
    }
    /// Unsigned and signed Exp-Golomb codes.
    pub fn ue(&mut self, v: usize) -> &mut Self {
        let n = (v + 1).ilog2() as usize;
        self.put(n, 0).put(n + 1, v + 1)
    }
    pub fn se(&mut self, v: i32) -> &mut Self {
        self.ue(if v > 0 { 2 * v - 1 } else { -2 * v } as usize)
    }
    /// End a unit and separate zeros that would look like a start code.
    pub fn unit(&mut self) -> Vec<u8> {
        self.put(1, 1);
        let mut out = vec![];
        let mut zeros = 0;
        for &v in &self.data {
            if zeros >= 2 && v < 4 {
                out.push(3);
                zeros = 0
            }
            zeros = if v == 0 { zeros + 1 } else { 0 };
            out.push(v)
        }
        *self = Self::default();
        out
    }
}
