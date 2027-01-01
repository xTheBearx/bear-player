//! Profile-specific picture headers, motion ranges and field parameters.

use super::*;

type Header = (Params, Light);
impl Decoder {
    pub(super) fn simple_header(&mut self, b: &mut Bits) -> Option<Header> {
        let s = self.s;
        let mut p = self.simple_type(b)?;
        p.quantizer(&s, b)?;
        if s.extended {
            p.range = unary(b, true, 3)?
        }
        if s.multires && p.kind != B {
            let v = b.get(2)?;
            p.small = [v & 1 != 0, v & 2 != 0]
        } else {
            p.small = self.small
        }
        if s.x8 && matches!(p.kind, I | BI) && b.flag()? {
            return None;
        }
        let mut light = [None; 2];
        let size = self.blocks(&p);
        if matches!(p.kind, P | B) {
            light = self.progressive(&mut p, b, size)?
        }
        p.books(b)?;
        p.overlap = s.overlap && p.q >= 9 && p.kind != B;
        Some((p, light))
    }

    fn simple_type(&mut self, b: &mut Bits) -> Option<Params> {
        let s = self.s;
        b.skip(2 + usize::from(s.interp))?;
        let mut p = Params {
            reduced: s.range && b.flag()?,
            ..Default::default()
        };
        p.kind = if b.flag()? {
            P
        } else if !s.bframes || b.flag()? {
            I
        } else if p.fraction(b)? {
            BI
        } else {
            B
        };
        if matches!(p.kind, I | BI) {
            b.skip(7)?
        }
        // Rounding alternates between predicted pictures.
        match p.kind {
            I | BI => self.rounding = true,
            P => self.rounding = !self.rounding,
            _ => (),
        }
        p.rounding = self.rounding;
        Some(p)
    }
    // The size of a picture or field in macroblocks.
    pub(super) fn blocks(&self, p: &Params) -> (usize, usize) {
        let w = self.s.w.div_ceil(if p.small[0] { 32 } else { 16 });
        let h = self
            .s
            .h
            .div_ceil(if p.small[1] || p.field() { 32 } else { 16 });
        (w, h)
    }
    fn progressive(
        &self,
        p: &mut Params,
        b: &mut Bits,
        (mw, mh): (usize, usize),
    ) -> Option<super::Light> {
        let mut light = [None; 2];
        if p.kind == B {
            p.cubic = b.flag()?;
            p.halfpel = !p.cubic;
            p.kinds = bitplane(b, mw, mh)?;
        } else {
            light = p.mode(b)?;
            if p.mixed {
                p.kinds = bitplane(b, mw, mh)?
            }
        }
        p.skips = bitplane(b, mw, mh)?;
        p.vectors = b.get(2)?;
        p.pattern = b.get(2)?;
        p.transform(&self.s, b)?;
        Some(light)
    }
    pub(super) fn advanced_header(&mut self, b: &mut Bits) -> Option<Params> {
        let s = self.s;
        let mut p = self.advanced_type(b)?;
        self.windows(&mut p, b)?;
        if p.skipped {
            return Some(p);
        }
        p.rounding = b.flag()?;
        b.skip(usize::from(s.interlace))?;
        if p.field() {
            self.field_distances(&mut p, b)?;
        } else if !p.interlaced {
            b.skip(usize::from(s.interp))?;
            if p.kind == B && p.fraction(b)? {
                p.kind = BI
            }
        }
        Some(p)
    }
    fn advanced_type(&self, b: &mut Bits) -> Option<Params> {
        let s = &self.s;
        let coding = if s.interlace { table(b)? } else { 0 };
        let mut p = Params {
            interlaced: coding == 1,
            ..Default::default()
        };
        if coding == 2 {
            let v = b.get(3)?;
            let kinds = if v < 4 { [I, P] } else { [B, BI] };
            let pair = [kinds[v >> 1 & 1], kinds[v & 1]];
            p.pair = Some(pair);
            p.kind = pair[0]
        } else {
            let kind = unary(b, true, 4)?;
            p.skipped = kind == 4;
            p.kind = [P, B, I, BI, P][kind]
        }
        Some(p)
    }
    fn windows(&self, p: &mut Params, b: &mut Bits) -> Option<()> {
        let s = &self.s;
        if s.counter {
            b.skip(8)?
        }
        p.top_first = true;
        let mut windows = 1;
        if s.pulldown {
            if !s.interlace || s.segmented {
                windows += b.get(2)?
            } else {
                p.top_first = b.flag()?;
                windows += 1 + b.get(1)?
            }
        } else if s.interlace && !s.segmented {
            windows = 2
        }
        if s.pan && b.flag()? {
            b.skip(64 * windows)?
        }
        Some(())
    }
    fn field_distances(&mut self, p: &mut Params, b: &mut Bits) -> Option<()> {
        let s = &self.s;
        p.bottom = !p.top_first;
        if matches!(p.kind, B | BI) {
            p.fraction(b)?;
            let near = (self.refdist * p.fraction as usize) >> 8;
            p.distances = [near, self.refdist.saturating_sub(near + 1)]
        } else {
            self.refdist = 0;
            if s.refdist {
                self.refdist = b.get(2)?;
                if self.refdist == 3 {
                    self.refdist += unary(b, true, 14)?
                }
            }
            p.distances = [self.refdist; 2]
        }
        Some(())
    }
    // The part of the header that every field has.
    pub(super) fn common(&self, p: &mut Params, b: &mut Bits) -> Option<Light> {
        let s = &self.s;
        let (mw, mh) = self.blocks(p);
        p.quantizer(s, b)?;
        if s.post {
            b.skip(2)?
        }
        if matches!(p.kind, I | BI) {
            return self.intra_header(p, b, (mw, mh));
        }
        self.ranges(p, b)?;
        let light = if p.interlaced {
            self.frame_header(p, b, (mw, mh))?
        } else if p.field() {
            self.field_header(p, b, (mw, mh))?
        } else {
            self.progressive(p, b, (mw, mh))?
        };
        p.books(b)?;
        p.overlap = s.overlap && p.q >= 9 && p.kind != B;
        Some(light)
    }
    fn intra_header(
        &self,
        p: &mut Params,
        b: &mut Bits,
        (mw, mh): (usize, usize),
    ) -> Option<Light> {
        let s = &self.s;
        if p.interlaced {
            p.kinds = bitplane(b, mw, mh)?
        }
        // Raw flags for the macroblocks are None.
        p.ac = bitplane(b, mw, mh)?;
        p.overlap = s.overlap && p.q >= 9 && p.kind != B;
        if s.overlap && p.q <= 8 {
            let n = table(b)?;
            p.overlap = n > 0;
            if n == 2 {
                p.selective = true;
                p.smooth = bitplane(b, mw, mh)?
            }
        }
        p.books(b)?;
        p.quant = Some(QuantMap::read(b, s.dquant, p.q)?);
        Some([None; 2])
    }
    fn ranges(&self, p: &mut Params, b: &mut Bits) -> Option<()> {
        if p.interlaced && p.kind == B && p.fraction(b)? {
            return None;
        }
        self.motion_range(p, b)
    }
    fn motion_range(&self, p: &mut Params, b: &mut Bits) -> Option<()> {
        let s = &self.s;
        if p.field() && p.kind == P {
            p.two = b.flag()?;
            p.same = !p.two && b.flag()?
        }
        if s.extended {
            p.range = unary(b, true, 3)?
        }
        if s.extended_dmv && (p.interlaced || p.field()) {
            p.extend = unary(b, true, 3)?
        }
        Some(())
    }
    fn frame_header(
        &self,
        p: &mut Params,
        b: &mut Bits,
        (mw, mh): (usize, usize),
    ) -> Option<Light> {
        let s = &self.s;
        let mut light = [None; 2];
        p.cubic = true;
        p.mixed = p.kind == P && b.flag()?;
        if b.flag()? {
            light = [Some(intensity(b)?), None]
        }
        if p.kind == B {
            p.kinds = bitplane(b, mw, mh)?
        }
        p.skips = bitplane(b, mw, mh)?;
        p.modes = b.get(2)?;
        p.vectors = b.get(2)?;
        p.pattern = b.get(3)?;
        p.twos = b.get(2)?;
        if p.mixed || p.kind == B {
            p.fours = b.get(2)?
        }
        p.transform(s, b)?;
        Some(light)
    }
    fn field_header(
        &self,
        p: &mut Params,
        b: &mut Bits,
        (mw, mh): (usize, usize),
    ) -> Option<Light> {
        let s = &self.s;
        let light = p.mode(b)?;
        if p.kind == B {
            p.two = true;
            p.kinds = bitplane(b, mw, mh)?
        }
        p.modes = b.get(3)?;
        p.vectors = b.get(2 + usize::from(p.two))?;
        p.pattern = b.get(3)?;
        if p.mixed {
            p.fours = b.get(2)?
        }
        p.transform(s, b)?;
        Some(light)
    }
}
impl Params {
    fn books(&mut self, b: &mut Bits) -> Option<()> {
        let pick = |n| {
            if self.index <= 8 && n == 0 {
                113
            } else {
                96 + 2 * n
            }
        };
        let chroma = table(b)?;
        self.chroma = pick(chroma) + 1;
        self.luma = pick(chroma);
        if matches!(self.kind, I | BI) {
            self.luma = pick(table(b)?)
        }
        self.dc = 92 + 2 * b.get(1)?;
        Some(())
    }
}
