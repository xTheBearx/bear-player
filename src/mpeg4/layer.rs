//! Macroblocks of MPEG-4 Part 2, whole or in partitions.
use super::{tables::*, texture::Escape, *};
use crate::bits::Lookup;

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
        self.head.kind == Kind::S && self.stream.sprite == 2
    }
    fn step(&mut self, b: &mut Bits) -> Option<()> {
        let d = STEPS[b.get(2)?];
        self.set_quant(self.quant + d);
        Some(())
    }
    /// One macroblock. Returns whether it is the last one of its part.
    pub fn macroblock(&mut self, b: &mut Bits) -> Option<bool> {
        let bits;
        match self.head.kind {
            Kind::I => {
                bits = loop {
                    let v = INTRA_TYPE.read(b)?;
                    if v != 8 {
                        break v;
                    }
                };
                self.intra(b, bits & 3, bits & 4 != 0)?;
            }
            Kind::P | Kind::S => {
                bits = loop {
                    if b.flag()? {
                        self.skip();
                        return Some(self.ends(b));
                    }
                    let v = INTER_TYPE.read(b)?;
                    if v != 20 {
                        break v;
                    }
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
            self.intra_block(b, n, coded >> (5 - n) & 1 != 0, plain, None)?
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
        self.residual(b, coded, false)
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
        let next = self.next.clone()?;
        if next.kinds[i] & SKIPPED != 0 {
            self.mb.kind = EMPTY | SKIPPED;
            return Some(false);
        }
        if b.flag()? {
            self.direct(&next, [0; 2]);
            self.mb.kind |= EMPTY;
            return Some(false);
        }
        let empty = b.flag()?;
        let kind = B_TYPE.read(b)?;
        let coded = if empty { 0 } else { b.get(6)? };
        if kind != 0 && coded > 0 && b.flag()? {
            let d = if b.flag()? { 2 } else { -2 };
            self.set_quant(self.quant + d)
        }
        self.mb.forward = kind != 2;
        self.mb.backward = kind != 3;
        let mut fields = false;
        if self.stream.interlaced {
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
        }
        if kind == 0 {
            let v = [self.component(b, 0, 1)?, self.component(b, 0, 1)?];
            self.direct(&next, v)
        } else {
            for (list, used) in [self.mb.forward, self.mb.backward].into_iter().enumerate() {
                if !used {
                    continue;
                }
                let range = self.head.codes[list];
                for f in 0..1 + fields as usize {
                    let near = self.predicted[list][f];
                    let x = self.component(b, near[0], range)?;
                    let y = near[1];
                    let y = self.component(b, if fields { y / 2 } else { y }, range)?;
                    self.mb.vectors[list][f] = [x, y];
                    if fields {
                        self.predicted[list][f] = [x, 2 * y]
                    } else {
                        self.predicted[list] = [[x, y]; 2]
                    }
                }
            }
        }
        self.clean();
        self.residual(b, coded, false)?;
        Some(true)
    }
    /// Scale the vectors of the next picture to the time of this one.
    fn direct(&mut self, next: &Frame, d: Vector) {
        self.mb.forward = true;
        self.mb.backward = true;
        let i = self.index();
        let split = |p: i32, d: i32, [pp, pb]: [i64; 2]| {
            let (pp, pb) = (pp.max(1), pb);
            let p = p as i64;
            let a = (p * pb / pp) as i32 + d;
            let b = if d != 0 {
                a - p as i32
            } else {
                (p * (pb - pp) / pp) as i32
            };
            [a, b]
        };
        let set = |mb: &mut Macroblock, n: usize, v: [i16; 2], times| {
            for k in 0..2 {
                let [a, b] = split(v[k] as i32, d[k], times);
                mb.vectors[0][n][k] = a;
                mb.vectors[1][n][k] = b
            }
        };
        let kind = next.kinds[i];
        if kind & FOUR != 0 {
            self.mb.shape = Shape::Four;
            for n in 0..4 {
                let v = next.vectors[self.corner(n)];
                set(&mut self.mb, n, v, self.head.times)
            }
        } else if kind & FIELDS != 0 {
            self.mb.shape = Shape::Fields;
            let (v, select) = next.fields[i];
            self.mb.select = [select, [false, true]];
            for f in 0..2 {
                let d = select[f] as i64 - f as i64;
                let d = if self.head.top_first { -d } else { d };
                let times = self.head.field_times.map(|t| (t + d) & 0xffff);
                set(&mut self.mb, f, v[f], times)
            }
        } else {
            let v = next.vectors[self.corner(0)];
            set(&mut self.mb, 0, v, self.head.times);
            if self.quarter && !self.stream.bugs.direct_blocks {
                self.mb.shape = Shape::Four;
                for v in &mut self.mb.vectors {
                    *v = [v[0]; 4]
                }
            }
        }
    }
    /// The mean vector of global motion within the macroblock.
    fn mean(&self) -> Vector {
        let w = &self.head.warp;
        let fine = self.quarter as u32;
        let a = w.accuracy;
        let most = 1i32 << (self.head.codes[0] + 4);
        let round = |v: i64, n: u32| {
            if n == 0 {
                v
            } else {
                // Halves go away from zero.
                (v + (1 << (n - 1)) - i64::from(v <= 0)) >> n
            }
        };
        let [x, y] = self.at.map(|v| v as i32);
        let one = |k: usize| {
            let o = w.offset[0][k];
            let sum = if w.points == 1 {
                if self.stream.early_divx() && a >= fine {
                    (o / (1 << (a - fine))) as i64
                } else {
                    round((o as i64) << fine, a)
                }
            } else {
                let mut d = w.delta[k];
                d[k] = d[k].wrapping_sub(1 << (16 + a + 1));
                let start = o
                    .wrapping_add(d[0].wrapping_mul(16 * x))
                    .wrapping_add(d[1].wrapping_mul(16 * y));
                let mut sum = 0i32;
                for r in 0..16 {
                    let mut v = start.wrapping_add(d[1].wrapping_mul(r));
                    for _ in 0..16 {
                        sum = sum.wrapping_add(v >> 16);
                        v = v.wrapping_add(d[0])
                    }
                }
                round(sum as i64, a + 8 - fine)
            };
            sum.clamp(-most as i64, most as i64 - 1) as i32
        };
        [one(0), one(1)]
    }

    fn dc_step(&self, n: usize) -> i32 {
        let q = self.quant as usize;
        (if n < 4 { LUMA_DC[q] } else { CHROMA_DC[q] }) as i32
    }
    /// Complete a DC value from its difference. Returns it with the direction
    /// of prediction, true for above.
    fn complete_dc(&mut self, n: usize, d: i32) -> (i32, bool) {
        let (k, i) = self.place(n);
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
    /// An intra block. `plain` tells that its DC value has a code of its own.
    fn intra_block(
        &mut self,
        b: &mut Bits,
        n: usize,
        coded: bool,
        plain: bool,
        part: Option<bool>,
    ) -> Option<()> {
        let mut dc = 0;
        let above;
        let mut i = 0;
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
        if plain {
            i = 1
        }
        let c = &mut self.blocks[n];
        if coded {
            let scan = if self.head.alternate {
                &FROM_LEFT
            } else if !self.mb.ac {
                &ZIGZAG
            } else if above {
                &FROM_ABOVE
            } else {
                &FROM_LEFT
            };
            let (book, escape): (&Lookup, _) = if part.is_some() && self.stream.reversible {
                (&INTRA_REVERSIBLE, Escape::Reversible)
            } else {
                (&INTRA_CODES, Escape::Mpeg4)
            };
            texture::read(b, c, book, escape, scan, i, (1, 0))?.then_some(())?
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
        match &self.stream.matrices {
            Some(m) => texture::scale_intra(c, q, &m[0]),
            None => texture::scale(c, q, (q - 1) | 1),
        }
        Some(())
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
            for k in 1..8 {
                let (v, at) = if above {
                    (ac[8 + k], k)
                } else {
                    (ac[k], 8 * k)
                };
                let mut v = v as i32;
                if q != self.quant {
                    v *= q;
                    v = (v + v.signum() * (self.quant >> 1)) / self.quant
                }
                c[at] = (c[at] + v) as i16 as i32
            }
        }
        m.keep(i, c)
    }
    fn inter_block(&mut self, b: &mut Bits, n: usize, reversible: bool) -> Option<()> {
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
        let scale = if self.stream.matrices.is_some() {
            (1, 0)
        } else {
            (2 * q, (q - 1) | 1)
        };
        texture::read(b, c, book, escape, scan, 0, scale)?.then_some(())?;
        if let Some(m) = &self.stream.matrices {
            texture::scale_inter(c, q, &m[1])
        }
        Some(())
    }

    /// Look for the end of a part of the picture after each macroblock.
    fn ends(&self, b: &mut Bits) -> bool {
        let next = self.next_part(b);
        let me = self.index() as i64 + 1;
        if next == 0 {
            return false;
        }
        if me >= next || self.head.kind != Kind::B {
            return true;
        }
        // Macroblocks that the next picture skips may follow unseen.
        let i = self.index() + 1;
        let skipped = |f: &Arc<Frame>| f.kinds.get(i).is_some_and(|k| k & SKIPPED != 0);
        !self.next.as_ref().is_some_and(skipped)
    }
    /// The first macroblock of the next part if this one ends here, negative
    /// if that is unknown, or zero.
    fn next_part(&self, b: &mut Bits) -> i64 {
        if self.stream.bugs.padding && !self.stream.resync {
            return 0;
        }
        let end = b.data.len() * 8;
        let blocks = self.count[0] * self.count[1];
        let mut pos = b.pos;
        let mut v = b.peek(16);
        let kind = match self.head.kind {
            Kind::I => 1,
            Kind::P => 2,
            Kind::S => 4,
            Kind::B => 0,
        };
        // Stuffing may precede the marker.
        while v <= 0xff {
            if kind == 0 || v >> (8 - kind) != 1 || self.stream.partitioned {
                break;
            }
            if b.pos + 8 + kind > b.end {
                return 0;
            }
            b.pos += 8 + kind;
            pos += 8 + kind;
            v = b.peek(16)
        }
        if pos + 8 >= end {
            return if v >> 8 | 0x7f >> (7 - (pos & 7)) == 0x7f {
                blocks as i64
            } else {
                0
            };
        }
        const PREFIX: [usize; 8] = [0x7f00, 0x7e00, 0x7c00, 0x7800, 0x7000, 0x6000, 0x4000, 0];
        if v != PREFIX[pos & 7] {
            return 0;
        }
        let mut c = b.clone();
        c.pos = (c.pos + 1).next_multiple_of(8);
        let mut n = 0;
        while n < 32 && c.get(1).unwrap_or(0) == 0 {
            n += 1
        }
        let next = c.get(headers::bits_for(blocks)).unwrap_or(0);
        if n < self.head.prefix() {
            0
        } else if next == 0 || next > blocks || c.pos + 6 > end {
            -1
        } else {
            next as i64
        }
    }

    /// Read types, vectors and DC values, which come before the rest.
    pub fn partitions(&mut self, b: &mut Bits) -> Option<()> {
        let intra = self.head.kind == Kind::I;
        let n = self.first_part(b)?;
        if n == 0 {
            return None;
        }
        self.left = n;
        // Stuffing, then the marker.
        let (bits, marker, size) = if intra {
            (9, DC_MARKER, 19)
        } else {
            (10, MOTION_MARKER, 17)
        };
        while b.peek(bits) == 1 {
            b.skip(bits)?
        }
        (b.get(size)? == marker).then_some(())?;
        self.second_part(b, n)
    }
    fn advance(&mut self) {
        self.at[0] += 1;
        if self.at[0] == self.count[0] {
            self.at = [0, self.at[1] + 1]
        }
        if self.at == [self.start[0], self.start[1] + 1] {
            self.first = false
        }
    }
    fn first_part(&mut self, b: &mut Bits) -> Option<usize> {
        let mut n = 0;
        while self.at[1] < self.count[1] {
            let i = self.index();
            let mut p = Part::default();
            self.mb = Macroblock::default();
            if self.head.kind == Kind::I {
                let bits = loop {
                    if b.peek(19) == DC_MARKER {
                        return Some(n);
                    }
                    let v = INTRA_TYPE.read(b)?;
                    if v != 8 {
                        break v;
                    }
                };
                p.kind = INTRA;
                p.coded = bits as u8 & 3;
                if bits & 4 != 0 {
                    self.step(b)?
                }
                self.quants[i] = self.quant as u8;
                p.above = self.split_dc(b)?
            } else {
                let bits = loop {
                    if b.peek(17) == MOTION_MARKER {
                        return Some(n);
                    }
                    if b.flag()? {
                        break 32;
                    }
                    let v = INTER_TYPE.read(b)?;
                    if v != 20 {
                        break v;
                    }
                };
                p.coded = bits as u8 & 11;
                if bits == 32 {
                    self.clean();
                    p.kind = EMPTY;
                    p.global = self.global();
                    let v = if p.global { self.mean() } else { [0; 2] };
                    self.fill(v, false)
                } else if bits & 4 != 0 {
                    p.kind = INTRA;
                    self.fill([0; 2], false)
                } else {
                    self.clean();
                    p.global = self.global() && bits & 16 == 0 && b.flag()?;
                    if bits & 16 != 0 {
                        self.four(b)?;
                        p.kind = FOUR
                    } else {
                        let v = if p.global {
                            self.mean()
                        } else {
                            let near = self.expect(0, false);
                            let range = self.head.codes[0];
                            [
                                self.component(b, near[0], range)?,
                                self.component(b, near[1], range)?,
                            ]
                        };
                        self.fill(v, false)
                    }
                }
            }
            self.parts[i] = p;
            n += 1;
            self.advance()
        }
        Some(n)
    }
    fn split_dc(&mut self, b: &mut Bits) -> Option<u8> {
        let mut above = 0;
        for n in 0..6 {
            let d = texture::dc(b, n > 3)?;
            above = above << 1 | self.complete_dc(n, d).1 as u8
        }
        Some(above)
    }
    fn second_part(&mut self, b: &mut Bits, count: usize) -> Option<()> {
        self.at = self.start;
        self.first = true;
        for _ in 0..count {
            let i = self.index();
            let mut p = *self.parts.get(i)?;
            if self.head.kind == Kind::I {
                p.ac = b.flag()?;
                p.coded |= (LUMA.read(b)? as u8) << 2
            } else {
                let step = p.coded & 8 != 0;
                p.coded &= 3;
                if p.kind & INTRA != 0 {
                    p.ac = b.flag()?;
                    p.coded |= (LUMA.read(b)? as u8) << 2;
                    if step {
                        self.step(b)?
                    }
                    p.above = self.split_dc(b)?
                } else if p.kind & EMPTY != 0 {
                    p.coded = 0
                } else {
                    p.coded |= (LUMA.read(b)? as u8 ^ 15) << 2;
                    if step {
                        self.step(b)?
                    }
                }
                self.quants[i] = self.quant as u8
            }
            self.parts[i] = p;
            self.advance()
        }
        Some(())
    }
    /// Coefficients of a macroblock whose other parts are known.
    pub fn split(&mut self, b: &mut Bits) -> Option<bool> {
        let i = self.index();
        let p = self.parts[i];
        let plain = self.quant < self.head.dc_limit;
        self.set_quant(self.quants[i] as i32);
        self.mb.kind = p.kind;
        self.mb.global = p.global;
        for n in 0..4 {
            self.mb.vectors[0][n] = self.now.vectors[self.corner(n)].map(i32::from)
        }
        if p.kind & INTRA != 0 {
            self.mb.intra = true;
            self.mb.ac = p.ac;
            for n in 0..6 {
                let coded = p.coded >> (5 - n) & 1 != 0;
                let above = p.above >> (5 - n) & 1 != 0;
                self.intra_block(b, n, coded, plain, Some(above))?
            }
        } else {
            if p.kind & FOUR != 0 {
                self.mb.shape = Shape::Four
            }
            if p.kind & EMPTY != 0 && !p.global {
                self.mb.kind |= SKIPPED
            }
            self.residual(b, p.coded as usize, self.stream.reversible)?
        }
        self.left -= 1;
        if self.left == 0 {
            return Some(true);
        }
        let more = self.next_part(b) != 0;
        let next = self.parts.get(i + 1).is_some_and(|p| p.coded > 0);
        Some(more && next)
    }
}
