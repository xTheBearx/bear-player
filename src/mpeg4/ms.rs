//! Microsoft's variants: MS-MPEG4 1 to 3 and Windows Media Video 7 and 8.
use super::{motion::Vector, tables::*, texture::Entry, *};
use crate::bits::Lookup;
mod coefficients;
mod header;

mod runs;
mod windows;
use runs::read;

/// What headers tell, and values that last for more than one macroblock.
#[derive(Clone, Default)]
pub struct State {
    /// Rows of macroblocks in a slice.
    slice: usize,
    /// Macroblocks may be skipped.
    skips: bool,
    /// Books for luma and for chroma.
    books: [usize; 2],
    dc_book: usize,
    vector_book: usize,
    type_book: usize,
    /// Macroblocks choose books of their own.
    local: bool,
    /// The rounding changes with each picture.
    alternates: bool,
    rate: usize,
    /// Intra blocks tell the direction of their prediction.
    directed: bool,
    direction: usize,
    /// Lengths of levels and runs without codes.
    lengths: Option<(usize, usize)>,
    /// Luma blocks with coefficients.
    coded: Vec<bool>,
    /// The last DC values of each plane.
    dc: [i32; 3],
    windows: Windows,
}
/// What only the last version has.
#[derive(Clone, Default)]
struct Windows {
    cubic: bool,
    filter: bool,
    splits: bool,
    other_intra: bool,
    choose_vector: bool,
    local: bool,
    /// Skipped macroblocks.
    map: Vec<bool>,
    /// The picture uses the bicubic filter.
    smooth: bool,
    shift: bool,
    /// How the picture or the macroblock splits blocks, if not each its own.
    split: Option<usize>,
    kinds: [usize; 6],
}
impl State {
    fn select_books(&mut self, b: &mut Bits, version: u8, intra: bool) -> Option<()> {
        self.local = version == 4 && self.rate > 50 * 1024 && b.flag()?;
        if version < 3 {
            self.books = [2; 2]
        } else {
            if !self.local {
                let first = third(b)?;
                self.books = [if intra { third(b)? } else { first }, first]
            }
            self.dc_book = b.get(1)?;
            if !intra {
                self.vector_book = b.get(1)?
            }
        }
        self.type_book = 102;

        Some(())
    }
    pub fn cubic(&self) -> Option<bool> {
        self.windows.smooth.then_some(self.windows.shift)
    }
}

fn third(b: &mut Bits) -> Option<usize> {
    Some(if b.flag()? { 1 + b.get(1)? } else { 0 })
}
fn wrap(v: i32) -> i32 {
    match v {
        ..=-64 => v + 64,
        64.. => v - 64,
        _ => v,
    }
}

impl Decoder {
    /// Rows up to the end of a slice.
    fn ms_slice(&mut self, b: &mut Bits, version: u8) -> Option<()> {
        self.start = self.at;
        self.first = true;
        let end = self.count[1].min(self.at[1] + self.ms.slice);
        while self.at[1] < end {
            self.first = self.at[1] == self.start[1];
            self.ms.dc = [128; 3];
            while self.at[0] < self.count[0] {
                self.mb = Macroblock::default();
                let done = match version {
                    ..=2 => self.old_macroblock(b, version),
                    5 => self.windows_macroblock(b),
                    _ => self.ms_macroblock(b, version),
                };
                if done.is_none() {
                    self.blocks.fill([0; 64]);
                    return None;
                }
                self.remember();
                self.reconstruct();
                if self.modes.filter {
                    self.smooth()
                }
                self.at[0] += 1
            }
            self.at = [0, self.at[1] + 1]
        }
        Some(())
    }
    fn ms_skip(&mut self) {
        self.mb.kind = SKIPPED | EMPTY;
        self.ms_clean()
    }
    fn ms_clean(&mut self) {
        self.clean();
        for n in 0..4 {
            let i = self.corner(n);
            self.ms.coded[i] = false
        }
    }

    fn ms_blocks(&mut self, b: &mut Bits, coded: usize, version: u8) -> Option<()> {
        for n in 0..6 {
            self.ms_block(b, n, coded >> (5 - n) & 1 != 0, version)?
        }
        Some(())
    }
    fn old_type(&mut self, b: &mut Bits, version: u8, inter: bool) -> Option<usize> {
        let mut coded;
        if inter {
            coded = if version == 2 {
                SECOND_TYPE.read(b)?
            } else {
                INTER_TYPE.read(b)?
            };
            (coded < 8).then_some(())?;
            self.mb.intra = coded & 4 != 0;
            coded &= 3
        } else {
            coded = if version == 2 {
                SECOND_CHROMA.read(b)?
            } else {
                INTRA_TYPE.read(b)?
            };
            (coded < 4).then_some(())?;
            self.mb.intra = true
        }

        Some(coded)
    }
    fn old_vectors(&mut self, b: &mut Bits) -> Option<()> {
        let near = self.expect(0, false);
        for (i, base) in near.into_iter().enumerate() {
            let v = VECTOR.read(b)? as i32;
            let v = if v != 0 && b.flag()? { -v } else { v };
            self.mb.vectors[0][0][i] = wrap(base + v)
        }

        Some(())
    }
    fn old_macroblock(&mut self, b: &mut Bits, version: u8) -> Option<()> {
        let inter = self.head.kind == Kind::P;

        if inter && self.ms.skips && b.flag()? {
            self.ms_skip();
            return Some(());
        }

        let mut coded = self.old_type(b, version, inter)?;
        if self.mb.intra {
            self.mb.kind = INTRA;
            self.mb.ac = version == 2 && b.flag()?;
            coded |= LUMA.read(b)? << 2;
            if version == 1 && inter {
                coded ^= 0x3c
            }
        } else {
            self.ms_clean();
            coded |= LUMA.read(b)? << 2;
            if version == 1 || coded & 3 != 3 {
                coded ^= 0x3c
            }

            self.old_vectors(b)?;
        }
        self.ms_blocks(b, coded, version)
    }
    /// Coded blocks of a macroblock in an intra picture.
    fn ms_coded(&mut self, b: &mut Bits) -> Option<usize> {
        let mut coded = CODED.read(b)?;
        let stride = self.memory[0].stride;
        for n in 0..4 {
            let i = self.corner(n);
            let c = &mut self.ms.coded;
            let [left, corner, above] = [i - 1, i - 1 - stride, i - stride].map(|i| c[i]);
            let near = if corner == above { left } else { above };
            coded ^= (near as usize) << (5 - n);
            c[i] = coded >> (5 - n) & 1 != 0
        }
        Some(coded)
    }
    fn local_books(&mut self, b: &mut Bits, coded: usize) -> Option<()> {
        if self.ms.local && coded != 0 {
            self.ms.books = [third(b)?; 2]
        }
        Some(())
    }
    fn ms_vector(&mut self, b: &mut Bits, near: Vector) -> Option<Vector> {
        let v = match VECTORS[self.ms.vector_book].read(b)? {
            4096 => b.get(12)?,
            v => v,
        };
        let v = [v >> 6, v & 63];
        Some([0, 1].map(|i| wrap(near[i] + v[i] as i32 - 32)))
    }
    fn ms_macroblock(&mut self, b: &mut Bits, version: u8) -> Option<()> {
        (b.pos < b.data.len() * 8).then_some(())?;
        let coded = if self.head.kind == Kind::P {
            if self.ms.skips && b.flag()? {
                self.ms_skip();
                return Some(());
            }
            let v = TYPES[self.ms.type_book - 102].read(b)?;
            self.mb.intra = v & 64 != 0;
            v & 63
        } else {
            self.mb.intra = true;
            self.ms_coded(b)?
        };
        if self.mb.intra {
            self.ms_intra(b, coded)?
        } else {
            self.ms_clean();
            self.local_books(b, coded)?;
            let near = self.expect(0, false);
            self.mb.vectors[0][0] = self.ms_vector(b, near)?
        }
        self.ms_blocks(b, coded, version)
    }
    fn ms_intra(&mut self, b: &mut Bits, coded: usize) -> Option<()> {
        self.mb.kind = INTRA;
        self.mb.ac = b.flag()?;
        if self.ms.directed {
            self.ms.direction = DIRECTION.read(b)?
        }
        self.local_books(b, coded)
    }
}
/// How to read coefficients.
struct Reader<'a> {
    version: u8,
    quant: i32,
    book: &'a Lookup,
    scan: &'a [u8; 64],
    /// The first place, and what adds to long runs.
    from: (usize, usize),
    /// Factor of the levels and their distance from zero.
    scale: (i32, i32),
}
