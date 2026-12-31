//! Microsoft's variants: MS-MPEG4 1 to 3 and Windows Media Video 7 and 8.
use super::{motion::Vector, tables::*, texture::Entry, *};
use crate::bits::Lookup;
mod coefficients;
mod header;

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
    fn old_macroblock(&mut self, b: &mut Bits, version: u8) -> Option<()> {
        let inter = self.head.kind == Kind::P;
        let mut coded;
        if inter {
            if self.ms.skips && b.flag()? {
                self.ms_skip();
                return Some(());
            }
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
            let near = self.expect(0, false);
            for i in 0..2 {
                let v = VECTOR.read(b)? as i32;
                let v = if v != 0 && b.flag()? { -v } else { v };
                self.mb.vectors[0][0][i] = wrap(near[i] + v)
            }
        }
        for n in 0..6 {
            self.ms_block(b, n, coded >> (5 - n) & 1 != 0, version)?
        }
        Some(())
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
        for n in 0..6 {
            self.ms_block(b, n, coded >> (5 - n) & 1 != 0, version)?
        }
        Some(())
    }
    fn ms_intra(&mut self, b: &mut Bits, coded: usize) -> Option<()> {
        self.mb.kind = INTRA;
        self.mb.ac = b.flag()?;
        if self.ms.directed {
            self.ms.direction = DIRECTION.read(b)?
        }
        self.local_books(b, coded)
    }
    fn windows_macroblock(&mut self, b: &mut Bits) -> Option<()> {
        self.ms.windows.kinds = [0; 6];
        self.ms.windows.shift = false;
        let coded = if self.head.kind == Kind::P {
            if self.ms.windows.map.get(self.index()) == Some(&true) {
                self.ms_skip();
                return Some(());
            }
            (b.pos < b.data.len() * 8).then_some(())?;
            let v = TYPES[self.ms.type_book - 102].read(b)?;
            self.mb.intra = v & 64 != 0;
            v & 63
        } else {
            self.mb.intra = true;
            (b.pos < b.data.len() * 8).then_some(())?;
            self.ms_coded(b)?
        };
        if self.mb.intra {
            self.ms_intra(b, coded)?;
            for n in 0..6 {
                self.ms_block(b, n, coded >> (5 - n) & 1 != 0, 5)?
            }
            return Some(());
        }
        self.ms_clean();
        let near = self.windows_expect(b)?;
        self.local_books(b, coded)?;
        let mut split = self.ms.windows.split;
        if coded != 0 && split.is_none() && !b.flag()? {
            split = Some(third(b)?)
        }
        let v = self.ms_vector(b, near)?;
        self.mb.vectors[0][0] = v;
        let w = &mut self.ms.windows;
        w.shift = w.smooth && (v[0] | v[1]) & 1 != 0 && b.flag()?;
        for n in 0..6 {
            if coded >> (5 - n) & 1 != 0 {
                self.windows_block(b, n, split)?
            }
        }
        Some(())
    }
    /// The vector to expect, which may be chosen by a bit.
    fn windows_expect(&mut self, b: &mut Bits) -> Option<Vector> {
        let i = self.corner(0);
        let stride = self.memory[0].stride;
        let read = |i: usize| self.now.vectors[i].map(i32::from);
        let [left, above] = [read(i - 1), read(i - stride)];
        let w = &self.ms.windows;
        let far = (0..2).any(|k| (left[k] - above[k]).abs() >= 8);
        if self.at[0] > 0 && !self.first && !w.smooth && w.choose_vector && far {
            return Some(if b.flag()? { above } else { left });
        }
        if self.first {
            return Some(left);
        }
        let right = read(i + 2 - stride);
        Some([0, 1].map(|k| median(left[k], above[k], right[k])))
    }
    /// A block that may be split into two halves with transforms of their own.
    fn windows_block(&mut self, b: &mut Bits, n: usize, split: Option<usize>) -> Option<()> {
        let split = match split {
            Some(s) => s,
            None => third(b)?,
        };
        if split == 0 {
            return self.ms_block(b, n, true, 5);
        }
        self.ms.windows.kinds[n] = split;
        self.mb.coded[n] = true;
        let scan = if split == 1 { &WIDE } else { &TALL };
        let halves = [2, 3, 1][third(b)?];
        let q = self.quant;
        let how = || Reader {
            version: 5,
            quant: q,
            book: &RUNS[1 + 2 * self.ms.books[0]],
            scan,
            from: (0, 1),
            scale: (2 * q, (q - 1) | 1),
        };
        let mut lengths = self.ms.lengths;
        if halves & 1 != 0 {
            read(b, &mut self.blocks[n], how(), &mut lengths)?
        }
        if halves & 2 != 0 {
            let mut c = [0; 64];
            read(b, &mut c, how(), &mut lengths)?;
            // The second half takes the free places of the first one.
            for (i, v) in c.into_iter().enumerate().filter(|(_, v)| *v != 0) {
                self.blocks[n][i + if split == 1 { 32 } else { 4 }] = v
            }
        }
        self.ms.lengths = lengths;
        Some(())
    }
    /// Undo the split transforms.
    pub fn windows_split(&mut self, n: usize) -> bool {
        let c = &mut self.blocks[n];
        let mut d = [0; 64];
        match self.ms.windows.kinds[n] {
            1 => {
                d[..32].copy_from_slice(&c[32..]);
                transform::wide(c);
                transform::wide(&mut d);
                c[32..].copy_from_slice(&d[..32])
            }
            2 => {
                for (d, c) in d
                    .as_chunks_mut::<8>()
                    .0
                    .iter_mut()
                    .zip(c.as_chunks::<8>().0.iter())
                {
                    d[..4].copy_from_slice(&c[4..])
                }
                transform::tall(c);
                transform::tall(&mut d);
                for (d, c) in d
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .zip(c.as_chunks_mut::<8>().0.iter_mut())
                {
                    c[4..].copy_from_slice(&d[..4])
                }
            }
            _ => return false,
        }
        true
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
/// Lengths of levels and runs, which stay the same in the whole picture.
fn widths(b: &mut Bits, quant: i32) -> Option<(usize, usize)> {
    let mut n;
    if quant < 8 {
        n = b.get(3)?;
        if n == 0 {
            n = 8 + b.get(1)?
        }
    } else {
        n = 2;
        while n < 8 && !b.flag()? {
            n += 1
        }
    }
    Some((n, 3 + b.get(2)?))
}
fn read(
    b: &mut Bits,
    c: &mut Block,
    how: Reader,
    lengths: &mut Option<(usize, usize)>,
) -> Option<()> {
    let Reader {
        version,
        book,
        scan,
        ..
    } = how;
    let (mut i, more) = how.from;
    let (factor, away) = how.scale;
    loop {
        let e = Entry(book.read(b)?);
        let (mut level, mut run) = (e.level(), e.run());
        let mut last = e.last();
        let mut minus = None;
        if level == 0 {
            if version > 1 && b.flag()? {
                let e = Entry(book.read(b)?);
                (level, run, last) = (e.level() + e.top(), e.run(), e.last());
                (e.level() > 0).then_some(())?
            } else if version > 1 && b.flag()? {
                let e = Entry(book.read(b)?);
                (level, last) = (e.level(), e.last());
                run = e.run() + e.reach() + more - 1;
                (level > 0).then_some(())?
            } else {
                last = b.flag()?;
                if version < 4 {
                    run = b.get(6)?;
                    let v = b.get(8)? as i32;
                    level = v - (v & 128) * 2
                } else {
                    let (n, runs) = match *lengths {
                        Some(l) => l,
                        None => *lengths.insert(widths(b, how.quant)?),
                    };
                    run = b.get(runs)?;
                    let v = b.flag()?;
                    level = b.get(n)? as i32;
                    if v {
                        level = -level
                    }
                }
                minus = Some(level <= 0);
                level = level.abs()
            }
        }
        let minus = match minus {
            Some(m) => m,
            None => b.flag()?,
        };
        i += run;
        if i > 63 {
            // Encoders wrote too many, and other players do not mind.
            return (b.pos <= b.data.len() * 8).then_some(());
        }
        let v = level * factor + away;
        c[scan[i] as usize] = if minus { -v } else { v };
        if last {
            return Some(());
        }
        i += 1
    }
}
