//! Intra DC and AC prediction and inter residual reconstruction.
use super::*;

impl Decoder {
    fn dc_step(&self, n: usize) -> i32 {
        let q = self.quant as usize;
        (if n < 4 { LUMA_DC[q] } else { CHROMA_DC[q] }) as i32
    }
    /// Complete a DC value from its difference. Returns it with the direction
    /// of prediction, true for above.
    pub(super) fn complete_dc(&mut self, n: usize, d: i32) -> (i32, bool) {
        let (k, i) = self.place(n);

        let [a, b, c] = self.dc_predictors(n, k, i);
        let above = (a - b).abs() < (b - c).abs();
        let near = if above { c } else { a };
        let step = self.dc_step(n);
        let v = d + (near + (step >> 1)) / step;
        let most = if self.stream.bugs.wide_dc {
            i16::MAX as i32
        } else {
            2047
        };
        self.memory[k].dc[i] = (v * step).clamp(0, most) as i16;
        (v, above)
    }

    fn dc_predictors(&self, n: usize, k: usize, i: usize) -> [i32; 3] {
        let m = &self.memory[k];
        let mut a = m.dc[i - 1] as i32;
        let mut b = m.dc[i - 1 - m.stride] as i32;
        let mut c = m.dc[i - m.stride] as i32;
        let begins = self.at[0] == self.start[0];
        if self.first && n != 3 {
            if n != 2 {
                (b, c) = (1024, 1024)
            }
            if n != 1 && begins {
                (a, b) = (1024, 1024)
            }
        }
        if begins && self.at[1] == self.start[1] + 1 && matches!(n, 0 | 4 | 5) {
            b = 1024
        }

        [a, b, c]
    }
    /// An intra block. `plain` tells that its DC value has a code of its own.
    pub(super) fn intra_block(
        &mut self,
        b: &mut Bits,
        n: usize,
        coded: bool,

        (plain, part): (bool, Option<bool>),
    ) -> Option<()> {
        let (mut dc, above) = self.intra_dc(b, n, plain, part)?;
        if coded {
            self.intra_texture(b, n, above, (plain, part.is_some()))?;
        }
        if !plain {
            let d = self.blocks[n][0];
            dc = self.complete_dc(n, d).0
        }
        self.predict_ac(n, above);
        let q = self.quant;
        let step = self.dc_step(n);
        let c = &mut self.blocks[n];
        c[0] = (dc * step) as i16 as i32;
        match &self.stream.tools.matrices {
            Some(m) => texture::scale_intra(c, q, &m[0]),
            None => texture::scale(c, q, (q - 1) | 1),
        }
        Some(())
    }

    fn intra_dc(
        &mut self,
        b: &mut Bits,
        n: usize,
        plain: bool,
        part: Option<bool>,
    ) -> Option<(i32, bool)> {
        let mut dc = 0;
        let above;
        if let (true, Some(from_above)) = (plain, part) {
            let (k, i) = self.place(n);
            let step = self.dc_step(n);
            dc = (self.memory[k].dc[i] as i32 + (step >> 1)) / step;
            above = from_above
        } else if plain {
            let d = texture::dc(b, n > 3)?;
            (dc, above) = self.complete_dc(n, d)
        } else {
            above = self.complete_dc(n, 0).1
        }

        Some((dc, above))
    }
    fn intra_texture(
        &mut self,
        b: &mut Bits,
        n: usize,
        above: bool,
        (plain, partitioned): (bool, bool),
    ) -> Option<()> {
        let c = &mut self.blocks[n];
        let scan = if self.head.alternate {
            &FROM_LEFT
        } else if !self.mb.ac {
            &ZIGZAG
        } else if above {
            &FROM_ABOVE
        } else {
            &FROM_LEFT
        };
        let (book, escape): (&Lookup, _) = if partitioned && self.stream.tools.reversible {
            (&INTRA_REVERSIBLE, Escape::Reversible)
        } else {
            (&INTRA_CODES, Escape::Mpeg4)
        };
        escape
            .codes(book, scan)
            .read(b, c, plain as usize, (1, 0))?
            .then_some(())
    }
    /// Add the first row or column of a neighbour, and remember the result.
    pub fn predict_ac(&mut self, n: usize, above: bool) {
        let (k, i) = self.place(n);
        let m = &mut self.memory[k];
        let c = &mut self.blocks[n];
        if self.mb.ac {
            let [x, y] = self.at;
            let mw = self.count[0];
            let me = y * mw + x;
            let (from, near) = if above {
                let inside = matches!(n, 2 | 3) || y == 0;
                (i - m.stride, (!inside).then(|| me - mw))
            } else {
                let inside = matches!(n, 1 | 3) || x == 0;
                (i - 1, (!inside).then(|| me - 1))
            };
            let q = near.map_or(self.quant, |i| self.quants[i] as i32);
            let ac = &m.ac[from];

            Self::add_ac(c, ac, above, (q, self.quant));
        }
        m.keep(i, c)
    }

    fn add_ac(c: &mut [i32; 64], ac: &[i16; 16], above: bool, (q, quant): (i32, i32)) {
        for k in 1..8 {
            let (v, at) = if above {
                (ac[8 + k], k)
            } else {
                (ac[k], 8 * k)
            };
            let mut v = v as i32;
            if q != quant {
                v *= q;
                v = (v + v.signum() * (quant >> 1)) / quant
            }
            c[at] = (c[at] + v) as i16 as i32
        }
    }
    pub(super) fn inter_block(&mut self, b: &mut Bits, n: usize, reversible: bool) -> Option<()> {
        self.mb.coded[n] = true;
        let q = self.quant;
        let c = &mut self.blocks[n];
        let scan = if self.head.alternate {
            &FROM_LEFT
        } else {
            &ZIGZAG
        };
        let (book, escape): (&Lookup, _) = if reversible {
            (&INTER_REVERSIBLE, Escape::Reversible)
        } else {
            (&INTER_CODES, Escape::Mpeg4)
        };
        let scale = if self.stream.tools.matrices.is_some() {
            (1, 0)
        } else {
            (2 * q, (q - 1) | 1)
        };
        escape
            .codes(book, scan)
            .read(b, c, 0, scale)?
            .then_some(())?;
        if let Some(m) = &self.stream.tools.matrices {
            texture::scale_inter(c, q, &m[1])
        }
        Some(())
    }
}
