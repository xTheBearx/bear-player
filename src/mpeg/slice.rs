//! Reconstruct and conceal MPEG macroblocks within a slice.
use super::*;

/// State of one slice.
struct Slice {
    q: i32,
    dc: [i32; 3],
    /// Predictors by vector, direction and axis.
    mv: [[Vector; 2]; 2],
}
impl Coded<'_> {
    fn block(
        &self,
        b: &mut Bits,
        intra: bool,
        component: usize,
        slice: &mut Slice,
        coef: &mut [i32; 64],
    ) -> Option<()> {
        *coef = [0; 64];
        let mut pos = 0;
        let (p, s) = (self.p, self.s);
        if intra {
            let n = LOOKUP[4 + usize::from(component != 0)].read(b)?;
            let dc = &mut slice.dc[component];
            if n != 0 {
                let raw = b.get(n)? as i32;
                *dc += if raw < (1 << (n - 1)) {
                    raw + 1 - (1 << n)
                } else {
                    raw
                };
            }
            coef[0] = (*dc << (3 - p.precision)).clamp(-2048, 2047);
            pos = 1;
        }
        let chroma = component > 0 && s.chroma > 1;
        let matrix = &self.matrix[usize::from(!intra) + 2 * usize::from(chroma)];
        let scan = if p.alternate { &ALT } else { &Z };
        let book = &LOOKUP[usize::from(intra && p.table)];
        let mut parity = coef[0];
        loop {
            let code = if pos == 0 && b.peek(1) != 0 {
                b.skip(1)?;
                1
            } else {
                book.read(b)?
            };
            if code == 0 {
                break;
            }
            let level = if code == 2048 {
                pos += b.get(6)?;
                if s.second {
                    let v = b.get(12)? as i32;
                    (v ^ 2048) - 2048
                } else {
                    match b.get(8)? {
                        0 => b.get(8)? as i32,
                        128 => b.get(8)? as i32 - 256,
                        x => x as i8 as i32,
                    }
                }
            } else {
                pos += code >> 6;
                (code & 63) as i32 * if b.flag()? { -1 } else { 1 }
            };
            let i = *scan.get(pos)?;
            let quant = matrix[i] * slice.q;
            let mut v = (level * 2 + if intra { 0 } else { level.signum() }) * quant / 32;
            if !s.second && v & 1 == 0 {
                v -= v.signum()
            }
            v = v.clamp(-2048, 2047);
            coef[i] = v;
            parity ^= v;
            pos += 1;
        }
        if s.second && parity & 1 == 0 {
            coef[63] ^= 1
        }
        Some(())
    }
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
    pub(super) fn slice(&self, current: &mut Current, b: &mut Bits, row: usize) -> Option<()> {
        let (p, s) = (self.p, self.s);
        let q = p.scale(b)?;
        while b.flag()? {
            b.skip(8)?
        }
        let reset = [128i32 << p.precision; 3];
        let mut slice = Slice {
            q,
            dc: reset,
            mv: [[[0; 2]; 2]; 2],
        };
        let field = p.structure != FRAME;
        let own = if field { p.structure - TOP } else { 0 };
        // Zero vectors refer to the same field or frame.
        let still = if field { 1 } else { 2 };
        // MPEG-1 slices may continue on the next row.
        let mut cursor = row * s.columns;
        let mut last = None;
        let mut out: Block = [[0; 256]; 3];
        let mut coef = [0; 64];
        while b.end > b.pos && b.clone().get(11.min(b.end - b.pos))? != 0 {
            let mut gap = 0;
            loop {
                match LOOKUP[6].read(b)? {
                    34 => gap += 33,
                    35 => continue,
                    n => {
                        gap += n - 1;
                        break;
                    }
                }
            }
            if last.is_none() {
                cursor += gap
            } else if gap > 0 {
                slice.dc = reset;
                if p.kind == 2 {
                    slice.mv = Default::default()
                }
                let mode = if p.kind == 2 { 8 } else { last? & 12 };
                if mode == 0 || cursor < current.open || cursor + gap > current.filled.len() {
                    return None;
                }
                let m = Motion {
                    vectors: self.scaled(&slice.mv),
                    select: [[own; 2]; 2],
                };
                for _ in 0..gap {
                    let place = (cursor % s.columns, cursor / s.columns);
                    self.mix(current, place, mode, still, &m, &mut out)?;
                    self.put(current, place, &out);
                    current.filled[cursor] = true;
                    cursor += 1;
                }
            }
            if cursor >= current.filled.len() || cursor < current.open {
                return None;
            }
            let place = (cursor % s.columns, cursor / s.columns);
            let mut mode = LOOKUP[6 + p.kind].read(b)?;
            let intra = mode & 1 != 0;
            let mut kind = still;
            if mode & 12 != 0 && !(p.simple && !field) {
                kind = b.get(2)?;
                if kind == 0 {
                    return None;
                }
            }
            let interlaced = !field && !p.simple && mode & 3 != 0 && b.flag()?;
            if mode & 16 != 0 {
                slice.q = p.scale(b)?
            }
            let mut m = Motion {
                vectors: Default::default(),
                select: [[own; 2]; 2],
            };
            if intra && !p.conceal {
                slice.mv = Default::default()
            } else {
                for d in 0..2 {
                    if mode & (8 >> d) != 0 || intra && d == 0 {
                        self.vectors(b, d, kind, &mut slice.mv, &mut m)?
                    }
                }
                if intra {
                    b.skip(1)?
                }
            }
            if !intra {
                slice.dc = reset;
                if p.kind == 2 && mode & 8 == 0 {
                    slice.mv = Default::default();
                    kind = still;
                    mode |= 8
                }
                self.mix(current, place, mode, kind, &m, &mut out)?;
                self.put(current, place, &out);
            }
            let blocks = [6, 8, 12][s.chroma - 1];
            let pattern = if mode & 2 != 0 {
                // Zero is only useful when more chroma blocks follow.
                let v = if b.peek(9) == 1 {
                    b.skip(9)?;
                    0
                } else {
                    LOOKUP[2].read(b)?
                };
                v << (blocks - 6) | b.get(blocks - 6)?
            } else if intra {
                (1 << blocks) - 1
            } else {
                0
            };
            for j in (0..blocks).filter(|j| pattern >> (blocks - 1 - j) & 1 != 0) {
                let component = if j < 4 { 0 } else { 1 + (j & 1) };
                self.block(b, intra, component, &mut slice, &mut coef)?;
                idct::inverse(&mut coef);
                let (sx, sy) = if j < 4 { (0, 0) } else { s.shifts() };
                // Position in units of blocks.
                let (bx, by) = if j < 4 {
                    (j & 1, j >> 1)
                } else {
                    (j >> 3, j >> 1 & 1)
                };
                let stride = current.strides[component];
                let (mut first, mut step) = if field {
                    (own * stride, 2 * stride)
                } else {
                    (0, stride)
                };
                first += ((place.1 * 16) >> sy) * step + ((place.0 * 16) >> sx) + 8 * bx;
                if interlaced && sy == 0 {
                    first += by * step;
                    step *= 2
                } else {
                    first += 8 * by * step
                }
                let plane = &mut current.planes[component][first..];
                for (j, c) in coef.as_chunks::<8>().0.iter().enumerate() {
                    for (v, &c) in plane[j * step..][..8].iter_mut().zip(c) {
                        *v = (c + if intra { 0 } else { *v as i32 }).clamp(0, 255) as u8
                    }
                }
            }
            current.filled[cursor] = true;
            last = Some(mode);
            cursor += 1;
        }
        last.map(|_| ())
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
