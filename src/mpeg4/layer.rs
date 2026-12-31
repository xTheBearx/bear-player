//! Macroblocks of MPEG-4 Part 2, whole or in partitions.
use super::{tables::*, texture::Escape, *};
use crate::bits::Lookup;
mod coefficients;
mod partitions;
mod vectors;

/// What the first two partitions tell about a macroblock.
#[derive(Clone, Copy, Default)]
pub struct Part {
    kind: u8,
    global: bool,
    /// Coded blocks, and whether a new quantiser follows.
    coded: u8,
    ac: bool,
    /// One bit for each block predicted from above.
    above: u8,
}
const DC_MARKER: usize = 0x6b001;
const MOTION_MARKER: usize = 0x1f001;
const STEPS: [i32; 4] = [-1, -2, 1, 2];

impl Decoder {
    fn global(&self) -> bool {
        self.head.kind == Kind::S && self.stream.tools.sprite == 2
    }
    fn step(&mut self, b: &mut Bits) -> Option<()> {
        let d = STEPS[b.get(2)?];
        self.set_quant(self.quant + d);
        Some(())
    }
    /// One macroblock. Returns whether it is the last one of its part.
    pub fn macroblock(&mut self, b: &mut Bits) -> Option<bool> {
        match self.head.kind {
            Kind::I => {
                let bits = h263::unstuffed(b, &INTRA_TYPE, 8)?;
                self.intra(b, bits & 3, bits & 4 != 0)?;
            }
            Kind::P | Kind::S => {
                let Some(bits) = h263::inter_type(b)? else {
                    self.skip();
                    return Some(self.ends(b));
                };
                if bits & 4 != 0 {
                    self.intra(b, bits & 3, bits & 8 != 0)?
                } else {
                    self.inter(b, bits)?
                }
            }
            Kind::B => {
                if !self.bidirectional(b)? {
                    self.clean();
                    return Some(self.ends(b));
                }
            }
        }
        Some(self.ends(b))
    }
    fn skip(&mut self) {
        self.clean();
        self.mb.kind = EMPTY;
        if self.global() {
            self.mb.global = true;
            self.mb.vectors[0][0] = self.mean()
        } else {
            self.mb.kind |= SKIPPED
        }
    }
    fn intra(&mut self, b: &mut Bits, chroma: usize, step: bool) -> Option<()> {
        self.mb.intra = true;
        self.mb.kind = INTRA;
        self.mb.ac = b.flag()?;
        let coded = LUMA.read(b)? << 2 | chroma;
        let plain = self.quant < self.head.dc_limit;
        if step {
            self.step(b)?
        }
        if self.stream.interlaced {
            self.mb.interlaced = b.flag()?
        }
        for n in 0..6 {
            self.intra_block(b, n, coded >> (5 - n) & 1 != 0, (plain, None))?
        }
        Some(())
    }
    fn inter(&mut self, b: &mut Bits, bits: usize) -> Option<()> {
        self.clean();
        let four = bits & 16 != 0;
        self.mb.global = self.global() && !four && b.flag()?;
        let coded = (LUMA.read(b)? ^ 15) << 2 | bits & 3;
        if bits & 8 != 0 {
            self.step(b)?
        }
        if self.stream.interlaced && (coded > 0 || self.stream.bugs.field_always) {
            self.mb.interlaced = b.flag()?
        }

        self.inter_vectors(b, four)?;
        self.residual(b, coded, false)
    }
    fn inter_vectors(&mut self, b: &mut Bits, four: bool) -> Option<()> {
        let range = self.head.codes[0];
        if four {
            self.four(b)?
        } else if self.mb.global {
            self.mb.vectors[0][0] = self.mean()
        } else if self.stream.interlaced && b.flag()? {
            self.mb.kind = FIELDS;
            self.mb.shape = Shape::Fields;
            self.mb.select[0] = [b.flag()?, b.flag()?];
            let near = self.expect(0, false);
            for f in 0..2 {
                let x = self.component(b, near[0], range)?;
                let y = self.component(b, near[1] / 2, range)?;
                self.mb.vectors[0][f] = [x, y]
            }
        } else {
            let near = self.expect(0, false);
            let x = self.component(b, near[0], range)?;
            let y = self.component(b, near[1], range)?;
            self.mb.vectors[0][0] = [x, y]
        }

        Some(())
    }
    /// A vector for each luma block.
    pub fn four(&mut self, b: &mut Bits) -> Option<()> {
        self.mb.kind = FOUR;
        self.mb.shape = Shape::Four;
        for n in 0..4 {
            let near = self.expect(n, false);
            let range = self.head.codes[0];
            let v = [
                self.component(b, near[0], range)?,
                self.component(b, near[1], range)?,
            ];
            self.mb.vectors[0][n] = v;
            let i = self.corner(n);
            self.now.vectors[i] = v.map(|v| v as i16)
        }
        Some(())
    }
    fn residual(&mut self, b: &mut Bits, coded: usize, reversible: bool) -> Option<()> {
        for n in 0..6 {
            if coded >> (5 - n) & 1 != 0 {
                self.inter_block(b, n, reversible)?
            }
        }
        Some(())
    }
    /// Returns whether there is more than the prediction.
    fn bidirectional(&mut self, b: &mut Bits) -> Option<bool> {
        if self.at[0] == 0 {
            self.predicted = Default::default()
        }
        let i = self.index();
        let next = self.order.next.clone()?;
        if next.kinds[i] & SKIPPED != 0 {
            self.mb.kind = EMPTY | SKIPPED;
            return Some(false);
        }
        if b.flag()? {
            self.direct(&next, [0; 2]);
            self.mb.kind |= EMPTY;
            return Some(false);
        }

        let (kind, coded) = self.b_codes(b)?;
        let fields = self.b_fields(b, kind, coded)?;
        if kind == 0 {
            let v = [self.component(b, 0, 1)?, self.component(b, 0, 1)?];
            self.direct(&next, v)
        } else {
            self.bidirectional_vectors(b, fields)?;
        }
        self.clean();
        self.residual(b, coded, false)?;
        Some(true)
    }

    fn b_codes(&mut self, b: &mut Bits) -> Option<(usize, usize)> {
        let empty = b.flag()?;
        let kind = B_TYPE.read(b)?;
        let coded = if empty { 0 } else { b.get(6)? };
        if kind != 0 && coded > 0 && b.flag()? {
            let d = if b.flag()? { 2 } else { -2 };
            self.set_quant(self.quant + d)
        }
        self.mb.forward = kind != 2;
        self.mb.backward = kind != 3;

        Some((kind, coded))
    }
    fn b_fields(&mut self, b: &mut Bits, kind: usize, coded: usize) -> Option<bool> {
        if !self.stream.interlaced {
            return Some(false);
        }
        let mut fields = false;
        if coded > 0 {
            self.mb.interlaced = b.flag()?
        }
        if kind != 0 && b.flag()? {
            fields = true;
            self.mb.shape = Shape::Fields;
            for (list, used) in [self.mb.forward, self.mb.backward].into_iter().enumerate() {
                if used {
                    self.mb.select[list] = [b.flag()?, b.flag()?]
                }
            }
        }
        Some(fields)
    }
}
