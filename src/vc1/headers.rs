//! Sequence, picture and entry point header parsing.

use super::*;
impl Sequence {
    fn main_profile(b: &mut Bits) -> Option<()> {
        // Pictures with other chroma formats, sprites and those of beta
        // encoders with a different transform are not VC-1.
        if b.get(2)? > 1 || b.get(2)? != 0 {
            return None;
        }
        b.skip(8)?;
        Some(())
    }

    pub(super) fn wmv3(header: &[u8]) -> Option<Self> {
        let mut b = Bits::new(header);
        Self::main_profile(&mut b)?;
        let mut s = Self {
            filter: b.flag()?,
            x8: b.flag()?,
            multires: b.flag()?,
            ..Default::default()
        };
        if !b.flag()? {
            return None;
        }
        s.fast_uv = b.flag()?;
        s.extended = b.flag()?;
        s.dquant = b.get(2)?;
        s.variable = b.flag()?;
        if b.flag()? {
            return None;
        }
        s.overlap = b.flag()?;
        b.skip(1)?;
        s.range = b.flag()?;
        s.bframes = b.get(3)? != 0;
        s.quantizer = b.get(2)?;
        s.interp = b.flag()?;
        Some(s)
    }
    pub(super) fn header(data: &[u8]) -> Option<Self> {
        let mut b = Bits::new(data);
        if b.get(2)? != 3 {
            return None;
        }
        b.skip(3)?;
        if b.get(2)? != 1 {
            return None;
        }
        b.skip(8)?;
        let mut s = Self {
            advanced: true,
            post: b.flag()?,
            ..Default::default()
        };
        s.largest = [2 + 2 * b.get(12)?, 2 + 2 * b.get(12)?];
        s.pulldown = b.flag()?;
        s.interlace = b.flag()?;
        s.counter = b.flag()?;
        s.interp = b.flag()?;
        b.skip(1)?;
        s.segmented = b.flag()?;
        s.display(&mut b)?;
        if b.flag()? {
            s.buckets = b.get(5)?;
            b.skip(8 + 32 * s.buckets)?
        }
        Some(s)
    }

    fn display(&mut self, b: &mut Bits) -> Option<()> {
        if !b.flag()? {
            return Some(());
        }
        b.skip(28)?;
        if b.flag()? && b.get(4)? == 15 {
            b.skip(16)?
        }
        if b.flag()? {
            if b.flag()? {
                self.fps = (b.get(16)? + 1) as f64 / 32.
            } else {
                let n = [0, 24000, 25000, 30000, 50000, 60000, 48000, 72000];
                let n = n.get(b.get(8)?).copied().unwrap_or(0);
                let d = if b.get(4)? == 2 { 1001. } else { 1000. };
                self.fps = n as f64 / d
            }
        }
        if b.flag()? {
            b.skip(24)?
        }

        Some(())
    }
    pub(super) fn entry(&mut self, data: &[u8]) -> Option<()> {
        let mut b = Bits::new(data);
        b.skip(2)?;
        self.pan = b.flag()?;
        self.refdist = b.flag()?;
        self.filter = b.flag()?;
        self.fast_uv = b.flag()?;
        self.extended = b.flag()?;
        self.dquant = b.get(2)?;
        self.variable = b.flag()?;
        self.overlap = b.flag()?;
        self.quantizer = b.get(2)?;
        b.skip(8 * self.buckets)?;
        [self.w, self.h] = if b.flag()? {
            [2 + 2 * b.get(12)?, 2 + 2 * b.get(12)?]
        } else {
            self.largest
        };
        self.extended_dmv = self.extended && b.flag()?;
        for map in &mut self.maps {
            *map = if b.flag()? {
                Some(b.get(3)? as i32 + 9)
            } else {
                None
            }
        }
        Some(())
    }
}
impl Params {
    pub(super) fn field(&self) -> bool {
        self.pair.is_some()
    }
    pub(super) fn quantizer(&mut self, s: &Sequence, b: &mut Bits) -> Option<()> {
        self.index = b.get(5)?;
        if self.index == 0 {
            return None;
        }
        self.half = self.index <= 8 && b.flag()?;
        self.uniform = match s.quantizer {
            0 => self.index <= 8,
            1 => b.flag()?,
            2 => false,
            _ => true,
        };
        self.q = if s.quantizer == 0 {
            [
                0, 1, 2, 3, 4, 5, 6, 7, 8, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20,
                21, 22, 23, 24, 25, 27, 29, 31,
            ][self.index]
        } else {
            self.index
        };
        Some(())
    }
    // Returns whether the picture turns out to be independent.
    pub(super) fn fraction(&mut self, b: &mut Bits) -> Option<bool> {
        let code = b.get(3)?;
        let code = if code == 7 { 7 + b.get(4)? } else { code };
        if code == 22 {
            return Some(true);
        }
        self.fraction = *B_SCALE.get(code)?;
        Some(false)
    }
    pub(super) fn transform(&mut self, s: &Sequence, b: &mut Bits) -> Option<()> {
        self.quant = Some(QuantMap::read(b, s.dquant, self.q)?);
        self.fixed = if !s.variable {
            Some(0)
        } else if b.flag()? {
            Some(b.get(2)?)
        } else {
            None
        };
        Some(())
    }

    fn changes(&self, b: &mut Bits) -> Option<Light> {
        let mut light = [None; 2];
        // Both, the top or the bottom field.
        let which = if !self.field() || b.flag()? {
            3
        } else {
            1 << b.get(1)?
        };
        for (i, v) in light.iter_mut().enumerate() {
            if which >> i & 1 != 0 && (i == 0 || self.field()) {
                *v = Some(intensity(b)?)
            }
        }

        Some(light)
    }

    // Motion modes of progressive pictures and fields, and any changes of
    // the light: a mask of fields with a scale and an offset each.
    pub(super) fn mode(&mut self, b: &mut Bits) -> Option<Light> {
        let bidir = self.kind == B;
        let mut mode = unary(b, false, if bidir { 3 } else { 4 })?;
        let mut light = [None; 2];
        if bidir {
            mode += usize::from(mode == 3)
        } else if mode == 3 {
            mode = unary(b, false, 3)?;
            mode += usize::from(mode == 3);
            light = self.changes(b)?;
        }
        let low = self.q <= 12;
        self.mixed = mode == if low { 1 } else { 4 };
        let bilinear = mode == if low { 4 } else { 0 };
        self.cubic = !bilinear;
        self.halfpel = bilinear || mode == 2;
        Some(light)
    }
}
