//! H.263 transform coefficients and advanced intra prediction.
use super::*;

impl Decoder {
    fn escape(&self) -> Escape {
        if self.modes.flash {
            Escape::Flash
        } else {
            Escape::H263
        }
    }
    pub(super) fn h263_block(&mut self, b: &mut Bits, n: usize, coded: bool) -> Option<()> {
        let intra = self.mb.intra;
        if !coded && !intra {
            return Some(());
        }
        let q = if n < 4 {
            self.quant
        } else {
            self.chroma_quant()
        };
        if !intra {
            return self.h263_inter_coeffs(b, n, q);
        }
        if self.modes.advanced {
            return self.advanced_coeffs(b, n, q, coded);
        }

        self.baseline_coeffs(b, n, q, coded)
    }
    fn baseline_coeffs(&mut self, b: &mut Bits, n: usize, q: i32, coded: bool) -> Option<()> {
        let escape = self.escape();
        let away = (q - 1) | 1;
        let c = &mut self.blocks[n];
        let dc = match b.get(8)? as i32 {
            255 => 128,
            v => v,
        };
        if coded {
            let book: &Lookup = &INTER_CODES;
            escape
                .codes(book, &ZIGZAG)
                .read(b, c, 1, (2 * q, away))?
                .then_some(())?
        }
        c[0] = 8 * dc;
        Some(())
    }

    fn h263_inter_coeffs(&mut self, b: &mut Bits, n: usize, q: i32) -> Option<()> {
        let escape = self.escape();
        let away = (q - 1) | 1;
        let c = &mut self.blocks[n];
        self.mb.coded[n] = true;
        let start = b.pos;
        let scale = (2 * q, away);
        if !escape.codes(&INTER_CODES, &ZIGZAG).read(b, c, 0, scale)? {
            if !self.modes.second_table {
                return None;
            }
            // Too many coefficients mean that the other table was used.
            b.pos = start;
            c.fill(0);
            escape
                .codes(&ADVANCED, &ZIGZAG)
                .read(b, c, 0, scale)?
                .then_some(())?
        }
        Some(())
    }
    fn advanced_coeffs(&mut self, b: &mut Bits, n: usize, q: i32, coded: bool) -> Option<()> {
        let escape = self.escape();
        let c = &mut self.blocks[n];
        if coded {
            let scan = match (self.mb.ac, self.mb.from_left) {
                (false, _) => &ZIGZAG,
                (true, true) => &FROM_LEFT,
                (true, false) => &FROM_ABOVE,
            };
            escape
                .codes(&ADVANCED, scan)
                .read(b, c, 0, (1, 0))?
                .then_some(())?
        }
        self.predict_advanced(n, 2 * q);
        texture::scale(&mut self.blocks[n], q, 0);
        Some(())
    }

    fn advanced_dc(&self, n: usize) -> (i32, i32) {
        let (k, i) = self.place(n);
        let m = &self.memory[k];
        let mut a = m.dc[i - 1] as i32;
        let mut c = m.dc[i - m.stride] as i32;
        if self.first && n != 3 {
            if n != 2 {
                c = 1024
            }
            if n != 1 && self.at[0] == self.start[0] {
                a = 1024
            }
        }

        (a, c)
    }
    /// Coefficients from the blocks around, by Annex I.
    fn predict_advanced(&mut self, n: usize, step: i32) {
        let (a, c) = self.advanced_dc(n);
        let (k, i) = self.place(n);
        let m = &mut self.memory[k];
        let block = &mut self.blocks[n];
        let near = if self.mb.ac {
            let (near, from, base, step) = if self.mb.from_left {
                (a, i - 1, 0, 8)
            } else {
                (c, i - m.stride, 8, 1)
            };
            if near != 1024 {
                for k in 1..8 {
                    let v = &mut block[k * step];
                    *v = (*v + m.ac[from][base + k] as i32) as i16 as i32
                }
            }
            near
        } else {
            match (a != 1024, c != 1024) {
                (true, true) => (a + c) >> 1,
                (true, false) => a,
                _ => c,
            }
        };
        let v = (block[0] * step + near) as i16 as i32;
        block[0] = if v < 0 { 0 } else { v | 1 };
        m.dc[i] = block[0] as i16;
        m.keep(i, block)
    }
    /// Read the coefficients of a B picture inside of another one.
    pub(super) fn drop_blocks(&mut self, b: &mut Bits, coded: usize) -> Option<()> {
        let mut c = [0; 64];
        let escape = self.escape();
        for n in 0..6 {
            if coded >> (5 - n) & 1 != 0 {
                escape
                    .codes(&INTER_CODES, &ZIGZAG)
                    .read(b, &mut c, 0, (1, 0))?
                    .then_some(())?
            }
        }
        Some(())
    }
}
