//! Microsoft's variants: MS-MPEG4 1 to 3 and Windows Media Video 7 and 8.
use super::{motion::Vector, tables::*, texture::Entry, *};
use crate::bits::Lookup;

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
    pub fn ms_configure(&mut self, data: &[u8]) {
        let read = || {
            let mut b = Bits::new(data.get(..4)?);
            b.skip(5)?;
            let rate = b.get(11)? * 1024;
            let mut w = Windows::default();
            for v in [
                &mut w.cubic,
                &mut w.filter,
                &mut w.splits,
                &mut w.other_intra,
                &mut w.choose_vector,
                &mut w.local,
            ] {
                *v = b.flag()?
            }
            Some((rate, w, b.get(3)?))
        };
        if self.flavour == Flavour::Microsoft(5)
            && let Some((rate, w, slices)) = read()
        {
            self.ms.rate = rate;
            self.modes.filter = w.filter;
            self.ms.windows = w;
            self.stream.slices = slices.max(1)
        }
    }
    pub fn ms_packet(&mut self, m: &mut Media, data: &[u8], version: u8) -> Option<bool> {
        let mut b = Bits::new(data);
        b.end += SLACK;
        self.size = self.stream.size;
        let count = self.size.map(|v| v.div_ceil(16));
        let few = |b: &Bits| 8 * (8 * data.len()).saturating_sub(b.pos) < count[0] * count[1];
        if version == 5 {
            if !self.windows_header(&mut b)? {
                return Some(false);
            }
        } else {
            if few(&b) {
                return None;
            }
            self.ms_header(&mut b, version)?
        }
        self.transform = if version == 5 {
            Transform::Windows
        } else {
            Transform::Common
        };
        self.stream.ready = true;
        self.stream.pictures += 1;
        self.decode_with(m, &mut b, |d, b| {
            let s = &mut d.ms;
            s.lengths = None;
            s.coded.clear();
            s.coded.resize(d.memory[0].dc.len(), false);
            if version == 5 && d.windows_tables(b)? {
                return d.other_intra(b);
            }
            if version == 5 && few(b) && d.head.kind == Kind::I {
                return None;
            }
            while d.at[1] < d.count[1] {
                d.ms_slice(b, version)?;
                if b.pos > b.data.len() * 8 {
                    return None;
                }
                if version < 4 {
                    d.forget()
                }
            }
            if version < 4 && d.head.kind == Kind::I {
                d.extra(b, version)
            }
            Some(())
        })
    }
    /// Pictures of versions 1 to 4.
    fn ms_header(&mut self, b: &mut Bits, version: u8) -> Option<()> {
        if version == 1 {
            (b.get(32)? == 0x100).then_some(())?;
            b.skip(5)?
        }
        self.head.kind = match b.get(2)? {
            0 => Kind::I,
            1 => Kind::P,
            _ => return None,
        };
        self.head.quant = b.get(5)? as i32;
        (self.head.quant > 0).then_some(())?;
        let rows = self.size[1].div_ceil(16);
        let s = &mut self.ms;
        let intra = self.head.kind == Kind::I;
        s.directed = false;
        if intra {
            let code = b.get(5)?;
            s.slice = if version == 1 {
                (1..=rows).contains(&code).then_some(code)?
            } else {
                rows / code.checked_sub(22).filter(|&n| n > 0)?
            };
            // With more slices than rows only the first one exists.
            if s.slice == 0 {
                s.slice = rows
            }
            if version == 4 {
                b.skip(5)?;
                s.rate = b.get(11)? * 1024;
                s.alternates = b.flag()?
            }
        } else {
            if s.slice == 0 {
                s.slice = rows
            }
            s.skips = version == 1 || b.flag()?
        }
        s.local = version == 4 && s.rate > 50 * 1024 && b.flag()?;
        if version < 3 {
            s.books = [2; 2]
        } else {
            if !s.local {
                let first = third(b)?;
                s.books = [if intra { third(b)? } else { first }, first]
            }
            s.dc_book = b.get(1)?;
            if !intra {
                s.vector_book = b.get(1)?
            }
        }
        s.type_book = 102;
        let [w, h] = self.size;
        s.directed = version == 4 && !intra && w * h < 320 * 240 && s.rate <= 128 * 1024;
        self.head.low = intra || s.alternates && !self.head.low;
        Some(())
    }
    /// Follows intra pictures up to version 3.
    fn extra(&mut self, b: &mut Bits, version: u8) {
        let left = (b.data.len() * 8) as i64 - b.pos as i64;
        let need = if version == 3 { 17 } else { 16 };
        if left < need {
            self.ms.alternates = false
        } else if left < need + 8 {
            let _ = b.skip(16);
            self.ms.alternates = version == 3 && b.flag() == Some(true)
        }
    }
    /// The first header of version 5. Returns whether there is a picture.
    fn windows_header(&mut self, b: &mut Bits) -> Option<bool> {
        self.head.kind = if b.flag()? { Kind::P } else { Kind::I };
        if self.head.kind == Kind::I {
            b.skip(7)?
        }
        self.head.quant = b.get(5)? as i32;
        (self.head.quant > 0).then_some(())?;
        let [w, h] = self.size.map(|v| v.div_ceil(16));
        self.ms.slice = (h / self.stream.slices.max(1)).max(1);
        self.ms.directed = false;
        if self.head.kind == Kind::P && b.peek(1) != 0 {
            // All rows or columns may be skipped.
            let mut b = b.clone();
            let n = if b.get(2)? == 3 { w } else { h };
            for _ in 0..n {
                if !b.flag()? {
                    return Some(true);
                }
            }
            return Some(false);
        }
        Some(true)
    }
    /// Returns whether the picture is of the other intra kind.
    fn windows_tables(&mut self, b: &mut Bits) -> Option<bool> {
        let intra = self.head.kind == Kind::I;
        let s = &mut self.ms;
        let w = &mut s.windows;
        w.smooth = false;
        w.shift = false;
        w.map.clear();
        if intra {
            self.head.low = true;
            if w.other_intra && b.flag()? {
                return Some(true);
            }
        } else {
            let [mw, mh] = self.count;
            w.map = skipped(b, mw, mh)?;
            let choice = third(b)?;
            let group = (self.head.quant as usize - 1) / 10;
            s.type_book = 103 + (group.min(2) + 3 - choice) % 3;
            w.smooth = w.cubic && b.flag()?;
            w.split = Some(0);
            if w.splits {
                // Otherwise macroblocks tell.
                w.split = if b.flag()? { Some(third(b)?) } else { None }
            }
        }
        s.local = w.local && b.flag()?;
        if !s.local {
            let first = third(b)?;
            s.books = [if intra { third(b)? } else { first }, first]
        }
        s.dc_book = b.get(1)?;
        if !intra {
            s.vector_book = b.get(1)?;
            self.head.low = !self.head.low
        }
        Some(false)
    }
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
    fn ms_steps(&self, version: u8) -> [i32; 2] {
        let q = self.quant;
        match version {
            ..=2 => [8; 2],
            3 => [OLD_LUMA_DC[q as usize] as i32, 8 + (q - 3).max(0) / 2],
            _ => [8 + (q - 4).max(0) / 2, 8 + (q - 3).max(0) / 2],
        }
    }
    fn ms_block(&mut self, b: &mut Bits, n: usize, coded: bool, version: u8) -> Option<()> {
        let q = self.quant;
        let away = (q - 1) | 1;
        if !self.mb.intra {
            if !coded {
                return Some(());
            }
            self.mb.coded[n] = true;
            let how = Reader {
                version,
                quant: q,
                book: &RUNS[1 + 2 * self.ms.books[0]],
                scan: if version > 3 { &WMV_INTER } else { &ZIGZAG },
                from: (0, usize::from(version != 2)),
                scale: (2 * q, away),
            };
            return read(b, &mut self.blocks[n], how, &mut self.ms.lengths);
        }
        let step = self.ms_steps(version)[usize::from(n > 3)];
        let d = self.ms_dc(b, n, version)?;
        let (mut dc, above) = if version == 1 {
            let last = &mut self.ms.dc[n.saturating_sub(3)];
            *last += d;
            (*last, false)
        } else {
            self.ms_expect_dc(n, d, step, version)
        };
        if dc < 0 && self.ms.directed {
            dc = 0
        }
        if dc > 256 * step && !self.ms.directed {
            return None;
        }
        if coded {
            let scan = match (version > 3, self.mb.ac, above) {
                (false, false, _) => &ZIGZAG,
                (false, true, true) => &FROM_ABOVE,
                (false, true, false) => &FROM_LEFT,
                (true, false, _) => &WMV_INTRA,
                (true, true, true) => &WMV_FROM_ABOVE,
                (true, true, false) => &WMV_FROM_LEFT,
            };
            let book = if n < 4 {
                &RUNS[2 * self.ms.books[0]]
            } else {
                &RUNS[1 + 2 * self.ms.books[1]]
            };
            let how = Reader {
                version,
                quant: q,
                book,
                scan,
                from: (1, usize::from(version > 3)),
                scale: (1, 0),
            };
            read(b, &mut self.blocks[n], how, &mut self.ms.lengths)?
        }
        self.predict_ac(n, above);
        let c = &mut self.blocks[n];
        c[0] = (dc * step) as i16 as i32;
        texture::scale(c, q, away);
        Some(())
    }
    /// The difference of a DC value.
    fn ms_dc(&self, b: &mut Bits, n: usize, version: u8) -> Option<i32> {
        let chroma = usize::from(n > 3);
        if version < 3 {
            let n = SECOND_DC[chroma].read(b)?;
            if n == 0 {
                return Some(0);
            }
            let v = value(b, n)?;
            if n > 8 {
                b.skip(1)?
            }
            return Some(v);
        }
        let mut v = MS_DC[2 * self.ms.dc_book + chroma].read(b)?;
        if v == 119 {
            v = b.get(8)?;
            return Some(if b.flag()? { -(v as i32) } else { v as i32 });
        }
        let v = v as i32;
        Some(if v != 0 && b.flag()? { -v } else { v })
    }
    /// Complete a DC value. Returns whether it is like the one above.
    fn ms_expect_dc(&mut self, n: usize, d: i32, step: i32, version: u8) -> (i32, bool) {
        let (k, i) = self.place(n);
        let m = &self.memory[k];
        let mut near = [i - 1, i - 1 - m.stride, i - m.stride].map(|i| m.dc[i] as i32);
        if self.first && n & 2 == 0 && version < 4 {
            near[1] = 1024;
            near[2] = 1024
        }
        let [mut a, b, mut c] = near.map(|v| (v + (step >> 1)) / step);
        let above = if version < 4 {
            (a - b).abs() <= (b - c).abs()
        } else if !self.ms.directed || n == 3 {
            (a - b).abs() < (b - c).abs()
        } else if n == 1 || n == 2 {
            n == 2
        } else {
            [a, c] = self.averages(k, step);
            match self.ms.direction {
                0 => false,
                1 => n == 0,
                2 => n != 0,
                _ => true,
            }
        };
        let v = d + if above { c } else { a };
        self.memory[k].dc[i] = (v * step) as i16;
        (v, above)
    }
    /// Mean values of the decoded blocks to the left and above.
    fn averages(&self, k: usize, step: i32) -> [i32; 2] {
        let side = if k == 0 { 16 } else { 8 };
        let [x, y] = self.at;
        let stride = self.now.stride(k);
        let at = y * side * stride + x * side;
        let mean = |at: usize| {
            let rows = self.now.planes[k][at..].chunks(stride).take(8);
            let sum: i32 = rows.flat_map(|r| &r[..8]).map(|&v| v as i32).sum();
            (sum + 4 * step) / (8 * step)
        };
        let edge = (1024 + (step >> 1)) / step;
        [
            if x == 0 { edge } else { mean(at - 8) },
            if y == 0 { edge } else { mean(at - 8 * stride) },
        ]
    }
}

/// Which macroblocks a picture skips.
fn skipped(b: &mut Bits, mw: usize, mh: usize) -> Option<Vec<bool>> {
    let mode = b.get(2)?;
    if mode == 0 {
        return Some(vec![]);
    }
    let mut map = vec![false; mw * mh];
    let (groups, n) = if mode == 3 { (mw, mh) } else { (mh, mw) };
    for g in 0..groups {
        let all = mode > 1 && b.flag()?;
        for i in 0..n {
            let at = if mode == 3 { i * mw + g } else { g * mw + i };
            map[at] = all || b.flag()?
        }
    }
    Some(map)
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

#[test]
fn version_two_slice_count_uses_rows_and_rejects_zero_divisor() {
    let mut d = Decoder::new(Flavour::Microsoft(2));
    d.size = [64, 80];
    let mut b = Bits::new(&[0x0b, 0x80]);
    d.ms_header(&mut b, 2).unwrap();
    assert_eq!(d.ms.slice, 2);
    assert_eq!((b.pos, d.head.quant), (12, 5));
    assert!(d.ms_header(&mut Bits::new(&[0x0b, 0x60]), 2).is_none());
}
