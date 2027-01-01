//! Coefficients: their codes, prediction and scaling.
use super::{tables::*, value};
use crate::bits::{Bits, Lookup};

pub type Block = [i32; 64];

/// Ways to write what has no code.
#[derive(Clone, Copy, PartialEq)]
pub enum Escape {
    Mpeg4,
    Reversible,
    H263,
    /// Sorenson Spark with levels of seven or eleven bits.
    Flash,
}
/// What one entry of a run and level book stands for.
pub struct Entry(pub usize);
impl Entry {
    pub fn level(&self) -> i32 {
        self.0 as i32 & 63
    }
    pub fn run(&self) -> usize {
        self.0 >> 6 & 63
    }
    pub fn last(&self) -> bool {
        self.0 >> 12 & 1 != 0
    }
    /// The highest level with a code for this run.
    pub fn top(&self) -> i32 {
        self.0 as i32 >> 13 & 127
    }
    /// One more than the longest run with a code for this level.
    pub fn reach(&self) -> usize {
        self.0 >> 20
    }
}
pub fn sign(b: &mut Bits, level: i32) -> Option<i32> {
    Some(if b.flag()? { -level } else { level })
}

pub(super) struct Coding<'a> {
    book: &'a Lookup,
    scan: &'a [u8; 64],
    escape: Escape,
}

impl Escape {
    pub(super) fn codes<'a>(self, book: &'a Lookup, scan: &'a [u8; 64]) -> Coding<'a> {
        Coding {
            book,
            scan,
            escape: self,
        }
    }
    fn explicit(self, b: &mut Bits) -> Option<(i32, usize, bool)> {
        let (mut raw, run, last);
        match self {
            Escape::Mpeg4 => {
                last = b.flag()?;
                run = b.get(6)?;
                b.flag()?.then_some(())?;
                raw = b.get(12)? as i32;
                raw -= (raw & 0x800) * 2;
                b.flag()?.then_some(())?;
            }
            Escape::H263 => {
                last = b.flag()?;
                run = b.get(6)?;

                raw = Self::annex_t(b)?;
            }
            Escape::Flash => {
                let long = b.flag()?;
                last = b.flag()?;
                run = b.get(6)?;
                let n = if long { 11 } else { 7 };
                raw = b.get(n)? as i32;
                raw -= (raw >> (n - 1)) << n;
            }

            Escape::Reversible => return None,
        }
        Some((raw, run, last))
    }

    fn annex_t(b: &mut Bits) -> Option<i32> {
        let mut raw = b.get(8)? as i32;
        raw -= (raw & 128) * 2;
        if raw == -128 {
            // Annex T adds bits in reverse order.
            let low = b.get(5)? as i32;
            let high = b.get(6)? as i32;
            raw = ((high - (high & 32) * 2) * 32) | low
        }

        Some(raw)
    }
}

impl Coding<'_> {
    fn escaped(&self, b: &mut Bits, (factor, away): (i32, i32)) -> Option<(i32, usize, bool)> {
        if self.escape == Escape::Reversible {
            b.flag()?.then_some(())?;
            let last = b.flag()?;
            let run = b.get(6)?;
            b.flag()?.then_some(())?;
            let v = b.get(11)? as i32 * factor + away;
            (b.get(5)? == 16).then_some(())?;

            return Some((sign(b, v)? as i16 as i32, run, last));
        }
        let (raw, run, last) = if self.escape == Escape::Mpeg4 {
            self.mpeg_escape(b)?
        } else {
            self.escape.explicit(b)?
        };
        let v = raw * factor + if raw > 0 { away } else { -away };
        let level = match self.escape {
            Escape::Mpeg4 => v.clamp(-2048, 2047),
            _ if raw == 0 => 0,
            _ => v as i16 as i32,
        };
        Some((level, run, last))
    }
    fn mpeg_escape(&self, b: &mut Bits) -> Option<(i32, usize, bool)> {
        let extend_run = b.flag()?;
        if extend_run && b.flag()? {
            return self.escape.explicit(b);
        }
        let e = Entry(self.book.read(b)?);
        if e.level() == 0 {
            return None;
        }
        let (level, run) = if extend_run {
            (e.level(), e.run() + e.reach())
        } else {
            (e.level() + e.top(), e.run())
        };
        Some((sign(b, level)?, run, e.last()))
    }
    /// Read coefficients from position `i` on. `scale` holds the factor and the
    /// distance from zero of the quantiser. False means that there are too many.
    #[inline(never)]
    pub fn read(
        &self,
        b: &mut Bits,
        c: &mut Block,
        mut i: usize,
        (factor, away): (i32, i32),
    ) -> Option<bool> {
        loop {
            let e = Entry(self.book.read(b)?);
            let (level, run, last) = if e.level() != 0 {
                (sign(b, e.level() * factor + away)?, e.run(), e.last())
            } else {
                self.escaped(b, (factor, away))?
            };
            i += run;
            if i > 63 {
                return Some(false);
            }
            c[self.scan[i] as usize] = level;
            if last {
                return Some(true);
            }
            i += 1
        }
    }
}
/// The difference of a DC value.
pub fn dc(b: &mut Bits, chroma: bool) -> Option<i32> {
    let n = DC[chroma as usize].read(b)?;
    if n == 0 {
        return Some(0);
    }
    if n > 9 {
        return None;
    }
    let v = value(b, n)?;
    if n > 8 {
        b.skip(1)?
    }
    Some(v)
}

/// Values that later blocks may be predicted from, for one plane.
#[derive(Clone)]
pub struct Memory {
    pub stride: usize,
    pub dc: Vec<i16>,
    /// The first column and the first row of each block.
    pub ac: Vec<[i16; 16]>,
}
impl Memory {
    /// Room for one more block on each side.
    pub fn new(w: usize, h: usize) -> Self {
        let stride = w + 2;
        let n = stride * (h + 2);
        Self {
            stride,
            dc: vec![1024; n],
            ac: vec![[0; 16]; n],
        }
    }
    pub fn at(&self, x: usize, y: usize) -> usize {
        (y + 1) * self.stride + x + 1
    }
    pub fn clear(&mut self, i: usize) {
        self.dc[i] = 1024;
        self.ac[i] = [0; 16]
    }
    /// Remember the edge of a block.
    pub fn keep(&mut self, i: usize, c: &Block) {
        let ac = &mut self.ac[i];
        for k in 1..8 {
            ac[k] = c[8 * k] as i16;
            ac[8 + k] = c[k] as i16
        }
    }
}

/// Undo the quantisation of H.263, but for the first coefficient.
pub fn scale(c: &mut Block, quant: i32, away: i32) {
    for v in &mut c[1..] {
        *v = (*v * 2 * quant + v.signum() * away) as i16 as i32
    }
}
// Encoders and decoders avoid drift by making the sum of all odd.
fn odd(c: &mut Block) {
    let sum: i32 = c.iter().sum();
    c[63] ^= (sum & 1) ^ 1
}
pub fn scale_intra(c: &mut Block, quant: i32, matrix: &Block) {
    for (v, m) in c.iter_mut().zip(matrix).skip(1) {
        *v = (((v.abs() * 2 * quant * m) >> 4) * v.signum()) as i16 as i32
    }
    odd(c)
}
pub fn scale_inter(c: &mut Block, quant: i32, matrix: &Block) {
    for (v, m) in c.iter_mut().zip(matrix) {
        *v = ((((2 * v.abs() + 1) * 2 * quant * m) >> 5) * v.signum()) as i16 as i32
    }
    odd(c)
}

#[test]
fn explicit_levels_keep_sign_width_markers_and_positions() {
    let mut b = Bits::new(&[0b01000001, 0b10000000]);
    assert_eq!(Escape::Flash.explicit(&mut b), Some((-64, 1, true)));
    assert_eq!(b.pos, 15);
    let mut b = Bits::new(&[0b10000001, 0, 0x08, 0]);
    assert_eq!(Escape::H263.explicit(&mut b), Some((-1024, 0, true)));
    assert_eq!(b.pos, 26);
    let mut b = Bits::new(&[1, 0xff, 0xf8]);
    assert_eq!(Escape::Mpeg4.explicit(&mut b), Some((-1, 0, false)));
    assert_eq!(b.pos, 21);
    let mut b = Bits::new(&[1, 0xff, 0xf0]);
    assert_eq!(Escape::Mpeg4.explicit(&mut b), None);
}
