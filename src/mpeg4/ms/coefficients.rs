//! Decode MS-MPEG4 blocks and predict DC from earlier samples.
use super::*;

impl Decoder {
    fn ms_steps(&self, version: u8) -> [i32; 2] {
        let q = self.quant;
        match version {
            ..=2 => [8; 2],
            3 => [OLD_LUMA_DC[q as usize] as i32, 8 + (q - 3).max(0) / 2],
            _ => [8 + (q - 4).max(0) / 2, 8 + (q - 3).max(0) / 2],
        }
    }
    pub(super) fn ms_block(
        &mut self,
        b: &mut Bits,
        n: usize,
        coded: bool,
        version: u8,
    ) -> Option<()> {
        let q = self.quant;
        let away = (q - 1) | 1;
        if !self.mb.intra {
            if !coded {
                return Some(());
            }

            return self.ms_inter_coefficients(b, n, version);
        }
        let (dc, above, step) = self.ms_predict_dc(b, n, version)?;
        if coded {
            self.ms_intra_coefficients(b, n, version, above)?;
        }
        self.predict_ac(n, above);
        let c = &mut self.blocks[n];
        c[0] = (dc * step) as i16 as i32;
        texture::scale(c, q, away);
        Some(())
    }

    fn ms_inter_coefficients(&mut self, b: &mut Bits, n: usize, version: u8) -> Option<()> {
        let q = self.quant;
        let away = (q - 1) | 1;
        self.mb.coded[n] = true;
        let how = Reader {
            version,
            quant: q,
            book: &RUNS[1 + 2 * self.ms.books[0]],
            scan: if version > 3 { &WMV_INTER } else { &ZIGZAG },
            from: (0, usize::from(version != 2)),
            scale: (2 * q, away),
        };
        read(b, &mut self.blocks[n], how, &mut self.ms.lengths)
    }
    fn ms_predict_dc(&mut self, b: &mut Bits, n: usize, version: u8) -> Option<(i32, bool, i32)> {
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

        Some((dc, above, step))
    }
    fn ms_intra_coefficients(
        &mut self,
        b: &mut Bits,
        n: usize,
        version: u8,
        above: bool,
    ) -> Option<()> {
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
            quant: self.quant,
            book,
            scan,
            from: (1, usize::from(version > 3)),
            scale: (1, 0),
        };
        read(b, &mut self.blocks[n], how, &mut self.ms.lengths)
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

    fn ms_near_dc(&self, n: usize, version: u8, k: usize, i: usize) -> [i32; 3] {
        let m = &self.memory[k];
        let mut near = [i - 1, i - 1 - m.stride, i - m.stride].map(|i| m.dc[i] as i32);
        if self.first && n & 2 == 0 && version < 4 {
            near[1] = 1024;
            near[2] = 1024
        }

        near
    }
    /// Complete a DC value. Returns whether it is like the one above.
    fn ms_expect_dc(&mut self, n: usize, d: i32, step: i32, version: u8) -> (i32, bool) {
        let (k, i) = self.place(n);

        let near = self.ms_near_dc(n, version, k, i);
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
