//! Decode MPEG sequence and picture headers and apply size changes.

use super::*;

impl Decoder {
    pub(super) fn header(&mut self, m: &mut Media, id: u8, b: &mut Bits) -> Option<()> {
        match id {
            179 => self.sequence_header(m, b)?,
            0 => self.picture_header(b)?,
            181 => match b.get(4)? {
                1 => self.sequence_extension(m, b)?,
                2 => {
                    b.skip(3)?;
                    if b.flag()? {
                        m.signal.primaries = b.get(8)?;
                        m.signal.transfer = b.get(8)?;
                        m.signal.matrix = b.get(8)?
                    }
                }
                3 => self.matrices(b, true)?,
                8 => self.picture_extension(b)?,
                _ => (),
            },
            184 => {
                b.skip(25)?;
                self.closed = b.flag()?;
            }
            _ => (),
        }
        Some(())
    }
    fn sequence_header(&mut self, m: &mut Media, b: &mut Bits) -> Option<()> {
        let w = b.get(12)?;
        let h = b.get(12)?;
        b.skip(4)?;
        let fps = *[
            25.,
            24000. / 1001.,
            24.,
            25.,
            30000. / 1001.,
            30.,
            50.,
            60000. / 1001.,
            60.,
        ]
        .get(b.get(4)?)?;
        b.skip(30)?;
        let s = Sequence {
            w,
            h,
            fps,
            columns: w.div_ceil(16),
            rows: h.div_ceil(16),
            second: false,
            chroma: 1,
        };
        self.matrix = Some(Box::new([DEFAULT, [16; 64], DEFAULT, [16; 64]]));
        self.matrices(b, false)?;
        self.sequence = Some(s);
        self.resize(m)?;
        Some(())
    }
    fn picture_header(&mut self, b: &mut Bits) -> Option<()> {
        self.sequence.as_ref()?;
        b.skip(10)?;
        let kind = b.get(3)?;
        if !(1..=3).contains(&kind) {
            return None;
        }
        b.skip(16)?;
        self.p = Params {
            kind,
            ..Default::default()
        };
        for i in 0..kind - 1 {
            self.p.full[i] = b.flag()?;
            self.p.codes[i] = [b.get(3)?; 2]
        }
        Some(())
    }
    fn sequence_extension(&mut self, m: &mut Media, b: &mut Bits) -> Option<()> {
        let s = self.sequence.as_mut()?;
        b.skip(8)?;
        let progressive = b.flag()?;
        s.chroma = b.get(2)?;
        if s.chroma == 0 {
            s.chroma = 1;
            return None;
        }
        s.w = s.w & 4095 | b.get(2)? << 12;
        s.h = s.h & 4095 | b.get(2)? << 12;
        b.skip(21)?;
        let up = b.get(2)? + 1;
        s.fps *= up as f64 / (b.get(5)? + 1) as f64;
        s.second = true;
        s.columns = s.w.div_ceil(16);
        s.rows = if progressive {
            s.h.div_ceil(16)
        } else {
            2 * s.h.div_ceil(32)
        };
        self.resize(m)?;
        Some(())
    }
    fn picture_extension(&mut self, b: &mut Bits) -> Option<()> {
        let p = &mut self.p;
        for a in p.codes.iter_mut().flatten() {
            *a = b.get(4)?
        }
        p.full = [false; 2];
        p.precision = b.get(2)?;
        let structure = b.get(2)?;
        if structure == 0 {
            return None;
        }
        p.structure = structure;
        p.top_first = b.flag()?;
        p.simple = b.flag()?;
        p.conceal = b.flag()?;
        p.nonlinear = b.flag()?;
        p.table = b.flag()?;
        p.alternate = b.flag()?;
        Some(())
    }
    // Later sequence headers must describe pictures of the same size.
    pub(super) fn resize(&mut self, m: &mut Media) -> Option<()> {
        let s = self.sequence.as_ref()?;
        // Nothing is larger than 8K, apart from damaged headers, which would
        // take a gigabyte of memory.
        if s.w * s.h > 1 << 25 {
            return None;
        }
        if m.w == 0 || !self.sized {
            m.dimensions(s.w, s.h, s.fps)?
        }
        Some(())
    }
    /// Drop references of another size. A sequence header alone does not tell
    /// the colour layout yet, so only a picture can decide.
    pub(super) fn refit(&mut self) -> Option<()> {
        let s = self.sequence.as_ref()?;
        let chroma = [s.shifts().0, s.shifts().1];
        let stride = 16 * s.columns;
        let size = [stride, 16 * s.rows];
        let fits = |strides: [usize; 3], [y, u, _]: [usize; 3]| {
            strides[0] == stride
                && y == size[0] * size[1]
                && strides[1] == stride >> chroma[0]
                && u == (size[0] >> chroma[0]) * (size[1] >> chroma[1])
        };
        let mut refs = self.refs.iter().flatten();
        if refs.any(|r| !fits(r.strides, r.planes.each_ref().map(|p| p.len()))) {
            self.refs = Default::default();
            self.current = None
        }
        let sizes = |c: &Current| c.planes.each_ref().map(|p| p.rows().len());
        if self
            .current
            .as_ref()
            .is_some_and(|c| !fits(c.strides, sizes(c)))
        {
            self.current = None
        }
        Some(())
    }
}
