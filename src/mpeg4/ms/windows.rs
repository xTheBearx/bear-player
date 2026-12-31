//! Windows macroblocks, vector selection and half-block transforms.
use super::*;
impl Decoder {
    pub(super) fn windows_macroblock(&mut self, b: &mut Bits) -> Option<()> {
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
            return self.ms_blocks(b, coded, 5);
        }

        self.windows_inter(b, coded)
    }
    fn windows_inter(&mut self, b: &mut Bits, coded: usize) -> Option<()> {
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
        let halves = [2, 3, 1][third(b)?];

        self.read_halves(b, n, split, halves)
    }
    fn read_halves(&mut self, b: &mut Bits, n: usize, split: usize, halves: usize) -> Option<()> {
        let scan = if split == 1 { &WIDE } else { &TALL };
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
                for (d, c) in d.chunks_mut(8).zip(c.chunks(8)) {
                    d[..4].copy_from_slice(&c[4..])
                }
                transform::tall(c);
                transform::tall(&mut d);

                for (d, c) in d.chunks(8).zip(c.chunks_mut(8)) {
                    c[4..].copy_from_slice(&d[..4])
                }
            }
            _ => return false,
        }
        true
    }
}
