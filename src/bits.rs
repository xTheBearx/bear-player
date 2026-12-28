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
