//! Reconstruct and conceal MPEG macroblocks within a slice.
use super::*;
mod coefficients;

/// State of one slice.
struct Slice {
    q: i32,
    dc: [i32; 3],
    /// Predictors by vector, direction and axis.
    mv: [[Vector; 2]; 2],
    reset: [i32; 3],
    field: bool,
    own: usize,
    still: usize,
    cursor: usize,
    last: Option<usize>,
    out: Block,
    coef: [i32; 64],
}

impl Slice {
    fn new(b: &mut Bits, p: &Params, row: usize, cols: usize) -> Option<Self> {
        let q = p.scale(b)?;
        while b.flag()? {
            b.skip(8)?
        }
        let reset = [128i32 << p.precision; 3];
        let field = p.structure != FRAME;
        Some(Self {
            q,
            dc: reset,
            mv: [[[0; 2]; 2]; 2],
            reset,
            field,
            own: if field { p.structure - TOP } else { 0 },
            // Zero vectors refer to the same field or frame.
            still: if field { 1 } else { 2 },
            cursor: row * cols,
            last: None,
            out: [[0; 256]; 3],
            coef: [0; 64],
        })
    }
}

struct Macroblock {
    place: (usize, usize),
    mode: usize,
    intra: bool,
    kind: usize,
    interlaced: bool,
}

impl Macroblock {
    fn read_header(
        b: &mut Bits,
        p: &Params,
        slice: &mut Slice,
        place: (usize, usize),
    ) -> Option<Self> {
        let mode = LOOKUP[6 + p.kind].read(b)?;
        let intra = mode & 1 != 0;
        let mut kind = slice.still;
        if mode & 12 != 0 && (!p.simple || slice.field) {
            kind = b.get(2)?;
            if kind == 0 {
                return None;
            }
        }
        let read_dct = !slice.field && !p.simple && mode & 3 != 0;
        let interlaced = read_dct && b.flag()?;
        if mode & 16 != 0 {
            slice.q = p.scale(b)?
        }
        Some(Self {
            place,
            mode,
            intra,
            kind,
            interlaced,
        })
    }
}

fn gap(b: &mut Bits) -> Option<usize> {
    let mut gap = 0;
    loop {
        match LOOKUP[6].read(b)? {
            34 => gap += 33,
            35 => continue,
            n => return Some(gap + (n - 1)),
        }
    }
}

impl Coded<'_> {
    // Motion of all predictions in one direction.
    fn motion(
        &self,
        current: &Current,
        place: (usize, usize),
        kind: usize,
        d: usize,
        m: &Motion,
        out: &mut Block,
        average: bool,
    ) -> Option<()> {
        let p = self.p;
        let old = self.refs[if p.kind == 3 { d } else { 1 }].map(From::Old);
        let (x, y) = (16 * place.0, 16 * place.1);
        let all = Lines {
            first: 0,
            step: 1,
            count: 16,
        };
        if p.structure == FRAME {
            let old = old?;
            if kind == 2 {
                self.predict(old, None, (x, y), m.vectors[0][d], all, out, average);
                return Some(());
            }
            for r in 0..2 {
                let lines = Lines {
                    first: r,
                    step: 2,
                    count: 8,
                };
                if kind == 1 {
                    let f = Some(m.select[r][d]);
                    self.predict(old, f, (x, y / 2), m.vectors[r][d], lines, out, average);
                    continue;
                }
                // Dual prime: the same field first, then the opposite one.
                let base = m.vectors[0][d];
                self.predict(old, Some(r), (x, y / 2), base, lines, out, false);
                let far = if p.top_first == (r == 0) { 1 } else { 3 };
                let v = other(base, m.vectors[1][d], far, r);
                self.predict(old, Some(1 - r), (x, y / 2), v, lines, out, true);
            }
            return Some(());
        }
        let own = p.structure - TOP;
        // The second field of a frame may refer to the first one.
        let source = |field: usize| {
            if p.kind != 3 && current.fields != 0 && field != own {
                Some(From::Now(current))
            } else {
                old
            }
        };
        match kind {
            1 => {
                let f = m.select[0][d];
                self.predict(
                    source(f)?,
                    Some(f),
                    (x, y),
                    m.vectors[0][d],
                    all,
                    out,
                    average,
                );
            }
            2 => {
                for r in 0..2 {
                    let f = m.select[r][d];
                    let lines = Lines {
                        first: 8 * r,
                        step: 1,
                        count: 8,
                    };
                    let at = (x, y + 8 * r);
                    self.predict(
                        source(f)?,
                        Some(f),
                        at,
                        m.vectors[r][d],
                        lines,
                        out,
                        average,
                    );
                }
            }
            _ => {
                let base = m.vectors[0][d];
                self.predict(source(own)?, Some(own), (x, y), base, all, out, false);
                let v = other(base, m.vectors[1][d], 1, own);
                self.predict(source(1 - own)?, Some(1 - own), (x, y), v, all, out, true);
            }
        }
        Some(())
    }
    // Copy a prediction, or gray where there is none, into the picture.
    fn put(&self, current: &mut Current, place: (usize, usize), block: &Block) {
        let s = self.s;
        let field = self.p.structure != FRAME;
        for (i, plane) in current.planes.iter_mut().enumerate() {
            let (sx, sy) = if i == 0 { (0, 0) } else { s.shifts() };
            let stride = current.strides[i];
            let (first, step) = if field {
                ((self.p.structure - TOP) * stride, 2 * stride)
            } else {
                (0, stride)
            };
            let at = first + ((place.1 * 16) >> sy) * step + ((place.0 * 16) >> sx);
            let plane = plane.from(at);
            for (j, row) in block[i]
                .as_chunks::<16>()
                .0
                .iter()
                .take(16 >> sy)
                .enumerate()
            {
                plane[j * step..][..16 >> sx].copy_from_slice(&row[..16 >> sx])
            }
        }
    }
}

impl Coded<'_> {
    pub(super) fn slice(
        &self,
        current: &mut Current,
        b: &mut Bits,
        start_row: usize,
    ) -> Option<()> {
        // MPEG-1 slices may continue on the next row.
        let columns = self.s.columns;
        let mut slice = Slice::new(b, self.p, start_row, columns)?;
        while b.end > b.pos && b.clone().get(11.min(b.end - b.pos))? != 0 {
            self.skip(current, &mut slice, gap(b)?)?;
            let cursor = slice.cursor;
            if cursor >= current.filled.len() || cursor < current.open {
                return None;
            }
            let place = (cursor % columns, cursor / columns);
            let mut mb = Macroblock::read_header(b, self.p, &mut slice, place)?;
            self.prediction(current, b, &mut slice, &mut mb)?;
            self.residual(current, b, &mut slice, &mb)?;
            current.filled[cursor] = true;
            slice.last = Some(mb.mode);
            slice.cursor += 1;
        }
        slice.last.map(|_| ())
    }

    fn skip(&self, c: &mut Current, s: &mut Slice, gap: usize) -> Option<()> {
        let Some(last) = s.last else {
            s.cursor += gap;
            return Some(());
        };
        if gap == 0 {
            return Some(());
        }
        s.dc = s.reset;
        if self.p.kind == 2 {
            s.mv = Default::default()
        }
        let mode = if self.p.kind == 2 { 8 } else { last & 12 };
        if mode == 0 || s.cursor < c.open || s.cursor + gap > c.filled.len() {
            return None;
        }
        let m = Motion {
            vectors: self.scaled(&s.mv),
            select: [[s.own; 2]; 2],
        };
        let columns = self.s.columns;
        for _ in 0..gap {
            let place = (s.cursor % columns, s.cursor / columns);
            self.mix(c, place, mode, s.still, &m, &mut s.out)?;
            self.put(c, place, &s.out);
            c.filled[s.cursor] = true;
            s.cursor += 1;
        }
        Some(())
    }

    fn prediction(
        &self,
        current: &mut Current,
        b: &mut Bits,
        s: &mut Slice,
        mb: &mut Macroblock,
    ) -> Option<()> {
        let m = self.read_motion_vectors(b, s, mb)?;
        if !mb.intra {
            s.dc = s.reset;
            if self.p.kind == 2 && mb.mode & 8 == 0 {
                s.mv = Default::default();
                mb.kind = s.still;
                mb.mode |= 8
            }
            self.mix(current, mb.place, mb.mode, mb.kind, &m, &mut s.out)?;
            self.put(current, mb.place, &s.out);
        }
        Some(())
    }

    fn read_motion_vectors(
        &self,
        bits: &mut Bits,
        s: &mut Slice,
        mb: &Macroblock,
    ) -> Option<Motion> {
        let mut m = Motion {
            vectors: Default::default(),
            select: [[s.own; 2]; 2],
        };
        if mb.intra && !self.p.conceal {
            s.mv = Default::default()
        } else {
            for d in 0..2 {
                if mb.mode & (8 >> d) != 0 || mb.intra && d == 0 {
                    self.vectors(bits, d, mb.kind, &mut s.mv, &mut m)?
                }
            }
            if mb.intra {
                bits.skip(1)?
            }
        }
        Some(m)
    }
    // Half sample vectors of the predictors.
    fn scaled(&self, mv: &[[Vector; 2]; 2]) -> [[Vector; 2]; 2] {
        mv.map(|r| std::array::from_fn(|d| r[d].map(|v| if self.p.full[d] { v * 2 } else { v })))
    }
    fn vectors(
        &self,
        b: &mut Bits,
        d: usize,
        kind: usize,
        mv: &mut [[Vector; 2]; 2],
        m: &mut Motion,
    ) -> Option<()> {
        let p = &self.p;
        let field = p.structure != FRAME;
        // Vectors for fields, two of them, and dual prime.
        let two = kind == if field { 2 } else { 1 };
        let dual = kind == 3;
        // Vectors for the fields of a frame picture have half the height.
        let half = !field && kind != 2;
        for r in 0..if two { 2 } else { 1 } {
            if (two || field) && !dual {
                m.select[r][d] = b.get(1)?
            }
            let mut extra = [0; 2];
            for axis in 0..2 {
                let shift = usize::from(half && axis == 1);
                let v = p.component(b, d, axis, mv[r][d][axis] >> shift)?;
                mv[r][d][axis] = v << shift;
                m.vectors[r][d][axis] = if p.full[d] { v * 2 } else { v };
                if dual && b.flag()? {
                    extra[axis] = if b.flag()? { -1 } else { 1 }
                }
            }
            if !two {
                mv[1][d] = mv[0][d]
            }
            if dual {
                m.vectors[1][d] = extra
            }
        }
        Some(())
    }
    fn mix(
        &self,
        current: &Current,
        place: (usize, usize),
        mode: usize,
        kind: usize,
        m: &Motion,
        out: &mut Block,
    ) -> Option<()> {
        if mode & 8 != 0 {
            self.motion(current, place, kind, 0, m, out, false)?
        }
        if mode & 4 != 0 {
            self.motion(current, place, kind, 1, m, out, mode & 8 != 0)?
        }
        Some(())
    }
    // Replace missing macroblocks with the same place in a reference.
    // Returns how many there are.
    pub(super) fn conceal(&self, current: &mut Current) -> usize {
        let mut count = 0;
        let still = if self.p.structure == FRAME { 2 } else { 1 };
        let own = if self.p.structure == FRAME {
            0
        } else {
            self.p.structure - TOP
        };
        let m = Motion {
            vectors: Default::default(),
            select: [[own; 2]; 2],
        };
        for i in 0..current.filled.len() {
            if !current.filled[i] {
                let place = (i % self.s.columns, i / self.s.columns);
                let mut out: Block = [[128; 256]; 3];
                let d = usize::from(self.p.kind == 3 && self.refs[0].is_none());
                let _ = self.motion(current, place, still, d, &m, &mut out, false);
                self.put(current, place, &out);
                count += 1;
            }
        }
        count
    }
}
