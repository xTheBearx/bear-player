//! H.263 with the annexes of its later versions, and Sorenson Spark.
use super::{headers::ASPECTS, tables::*, texture::Escape, *};
use crate::bits::Lookup;

/// Optional parts of the format in use.
#[derive(Clone, Copy, Default)]
pub struct Modes {
    /// Vectors that may be long, by Annex D of the first version.
    pub long: bool,
    /// The same by the second version.
    unlimited: bool,
    /// Annex F.
    pub overlapped: bool,
    /// Annex I.
    advanced: bool,
    /// Annex J.
    pub filter: bool,
    /// Annex K.
    sliced: bool,
    /// Annex S.
    second_table: bool,
    /// Annex T.
    pub modified_quant: bool,
    /// A picture has time codes of its own.
    clock: bool,
    /// B pictures inside of others by Annexes G and M, which are skipped.
    pair: u8,
    /// Levels as in later versions of Sorenson Spark.
    flash: bool,
    /// Nothing refers to this picture.
    pub disposable: bool,
}
const SIZES: [[usize; 2]; 5] = [[128, 96], [176, 144], [352, 288], [704, 576], [1408, 1152]];
const STEPS: [i32; 4] = [-1, -2, 1, 2];

impl Stream {
    /// Read the header of a picture. Returns whether it has content.
    pub fn h263(
        &mut self,
        flavour: Flavour,
        m: &mut Modes,
        v: &mut Vop,
        b: &mut Bits,
    ) -> Option<bool> {
        m.disposable = false;
        v.warp = Warp::default();
        v.codes = [1; 2];
        v.low = false;
        match flavour {
            Flavour::Flash => self.flash(m, v, b)?,
            Flavour::Intel => {
                if b.data.len() == 8 {
                    return Some(false);
                }
                self.intel(m, v, b)?
            }
            _ => self.standard(m, v, b)?,
        }
        if v.quant == 0 {
            return None;
        }
        self.ready = true;
        self.pictures += 1;
        Some(true)
    }
    /// Extra information that nobody uses.
    fn extra(b: &mut Bits) -> Option<()> {
        while b.flag()? {
            b.skip(8)?
        }
        Some(())
    }
    fn flash(&mut self, m: &mut Modes, v: &mut Vop, b: &mut Bits) -> Option<()> {
        *m = Modes::default();
        (b.get(17)? == 1).then_some(())?;
        m.flash = match b.get(5)? {
            0 => false,
            1 => true,
            _ => return None,
        };
        v.time = b.get(8)? as i64;
        self.size = match b.get(3)? {
            0 => [b.get(8)?, b.get(8)?],
            1 => [b.get(16)?, b.get(16)?],
            2 => [352, 288],
            3 => [176, 144],
            4 => [128, 96],
            5 => [320, 240],
            6 => [160, 120],
            _ => return None,
        };
        let kind = b.get(2)?;
        v.kind = if kind == 0 { Kind::I } else { Kind::P };
        m.disposable = kind > 1;
        b.skip(1)?;
        v.quant = b.get(5)? as i32;
        Self::extra(b)
    }
    fn intel(&mut self, m: &mut Modes, v: &mut Vop, b: &mut Bits) -> Option<()> {
        *m = Modes::default();
        (b.get(22)? == 32).then_some(())?;
        v.time = b.get(8)? as i64;
        (b.get(2)? == 2).then_some(())?;
        b.skip(3)?;
        let mut format = b.get(3)?;
        if matches!(format, 0 | 6) {
            return None;
        }
        v.kind = if b.flag()? { Kind::P } else { Kind::I };
        m.long = b.flag()?;
        (!b.flag()?).then_some(())?;
        m.overlapped = b.flag()?;
        m.pair = b.get(1)? as u8;
        if format < 6 {
            self.size = SIZES[format - 1];
            self.aspect = (12, 11)
        } else {
            // The container tells the size.
            format = b.get(3)?;
            if matches!(format, 0 | 7) {
                return None;
            }
            b.skip(2)?;
            m.filter = b.flag()?;
            b.skip(1)?;
            if b.flag()? {
                m.pair = 2
            }
            b.skip(10)?
        }
        if format == 6 {
            let aspect = b.get(4)?;
            b.skip(19)?;
            self.aspect = Self::shape(aspect, b)?
        }
        v.quant = b.get(5)? as i32;
        b.skip(1)?;
        if m.pair > 0 {
            b.skip(5)?
        }
        Self::extra(b)
    }
    fn shape(aspect: usize, b: &mut Bits) -> Option<(usize, usize)> {
        Some(match aspect {
            15 => (b.get(8)?, b.get(8)?),
            i => ASPECTS.get(i).copied().unwrap_or((1, 1)),
        })
    }
    fn standard(&mut self, m: &mut Modes, v: &mut Vop, b: &mut Bits) -> Option<()> {
        b.pos = b.pos.next_multiple_of(8);
        let from = b.pos / 8;
        let start = b.data.get(from..)?.windows(3);
        let at = start
            .take(1 << 16)
            .position(|w| w[..2] == [0, 0] && w[2] & 0xfc == 0x80)?;
        b.pos = (from + at) * 8 + 22;
        // Times have eight bits, which go on from the last ones.
        let last = v.time;
        let count = b.get(8)? as i64;
        let time = last + ((count - last + 128) & 255) - 128;
        (b.get(2)? == 2).then_some(())?;
        b.skip(3)?;
        let mut format = b.get(3)?;
        if format < 6 {
            *m = Modes::default();
            self.size = *SIZES.get(format.checked_sub(1)?)?;
            v.kind = if b.flag()? { Kind::P } else { Kind::I };
            m.long = b.flag()?;
            // Arithmetic coding did not find any use.
            (!b.flag()?).then_some(())?;
            m.overlapped = b.flag()?;
            m.pair = b.get(1)? as u8;
            v.quant = b.get(5)? as i32;
            b.skip(1)?;
            self.aspect = (12, 11);
            self.rate = [30000, 1001]
        } else {
            let update = b.get(3)?;
            if update == 1 {
                format = b.get(3)?;
                *m = Modes::default();
                m.clock = b.flag()?;
                m.unlimited = b.flag()?;
                let arithmetic = b.flag()?;
                m.overlapped = b.flag()?;
                m.advanced = b.flag()?;
                m.filter = b.flag()?;
                m.sliced = b.flag()?;
                b.skip(2)?;
                m.second_table = b.flag()?;
                m.modified_quant = b.flag()?;
                b.skip(4)?;
                (!arithmetic).then_some(())?
            } else if update != 0 {
                return None;
            }
            m.pair = 0;
            v.kind = match b.get(3)? {
                0 | 7 => Kind::I,
                1 => Kind::P,
                2 => {
                    m.pair = 3;
                    Kind::P
                }
                3 => Kind::B,
                _ => return None,
            };
            b.skip(2)?;
            v.low = b.flag()?;
            b.skip(4)?;
            if update == 1 {
                if format == 6 {
                    let aspect = b.get(4)?;
                    let w = (b.get(9)? + 1) * 4;
                    b.skip(1)?;
                    self.size = [w, b.get(9)? * 4];
                    self.aspect = Self::shape(aspect, b)?
                } else {
                    self.size = *SIZES.get(format.checked_sub(1)?)?;
                    self.aspect = (12, 11)
                }
                self.rate = [30000, 1001];
                if m.clock {
                    let base = 1000 + b.get(1)? as i64;
                    let factor = b.get(7)? as i64;
                    (factor > 0).then_some(())?;
                    self.rate = [1800000, base * factor]
                }
            }
            if m.clock {
                b.skip(2)?
            }
            if update == 1 {
                if m.unlimited && !b.flag()? {
                    b.skip(1)?
                }
                if m.sliced {
                    b.skip(2)?
                }
                if v.kind == Kind::B {
                    b.skip(8)?
                }
            }
            v.quant = b.get(5)? as i32
        }
        if m.pair > 0 {
            b.skip(5 + 2 * m.clock as usize)?
        }
        if v.kind == Kind::B {
            // The next picture came before this one.
            let distance = self.gap;
            let own = distance - (last - time);
            v.times = if own > 0 && own < distance {
                [distance, own]
            } else {
                [2, 1]
            }
        } else {
            self.gap = (time - last) & 0xffff;
            v.time = time
        }
        Self::extra(b)?;
        if m.sliced {
            (b.flag()?).then_some(())?;
            let blocks = self.size[0].div_ceil(16) * self.size[1].div_ceil(16);
            b.skip(address(blocks))?;
            (b.flag()?).then_some(())?
        }
        Some(())
    }
}
/// How many bits give the position of a slice.
fn address(blocks: usize) -> usize {
    match blocks - 1 {
        ..=47 => 6,
        48..=98 => 7,
        99..=395 => 9,
        396..=1583 => 11,
        1584..=6335 => 13,
        _ => 14,
    }
}

impl Decoder {
    /// The header of a group of blocks or a slice.
    pub fn group(&mut self, b: &mut Bits) -> Option<()> {
        let end = b.data.len() * 8;
        b.skip(16)?;
        let mut left = end.saturating_sub(b.pos).min(32);
        loop {
            if left <= 13 {
                return None;
            }
            if b.flag()? {
                break;
            }
            left -= 1
        }
        let [mw, mh] = self.count;
        let quant;
        if self.modes.sliced {
            b.flag()?.then_some(())?;
            let at = b.get(address(mw * mh))?;
            self.at = [at % mw, at / mw];
            if mw * mh > 1583 {
                b.flag()?.then_some(())?
            }
            quant = b.get(5)?;
            b.flag()?.then_some(())?;
            b.skip(2)?
        } else {
            let rows = match self.size[1] {
                ..=400 => 1,
                401..=800 => 2,
                _ => 4,
            };
            self.at = [0, b.get(5)? * rows];
            b.skip(2)?;
            quant = b.get(5)?
        }
        if self.at[1] >= mh || quant == 0 {
            return None;
        }
        self.quant = quant as i32;
        Some(())
    }
    fn h263_step(&mut self, b: &mut Bits) -> Option<()> {
        let q = if !self.modes.modified_quant {
            self.quant + STEPS[b.get(2)?]
        } else if b.flag()? {
            NEARBY[b.get(1)?][self.quant as usize] as i32
        } else {
            b.get(5)? as i32
        };
        self.set_quant(q);
        Some(())
    }
    /// The difference of a vector component by Annex D of the second version.
    fn unlimited(b: &mut Bits, near: i32) -> Option<i32> {
        if b.flag()? {
            return Some(near);
        }
        let mut v = 2 + b.get(1)? as i32;
        while b.flag()? {
            v = v << 1 | b.get(1)? as i32;
            if v >= 32768 {
                return None;
            }
        }
        Some(near + if v & 1 != 0 { -(v >> 1) } else { v >> 1 })
    }
    fn h263_vector(&mut self, b: &mut Bits, n: usize, back: bool) -> Option<Vector> {
        let near = self.expect(n, back);
        if !self.modes.unlimited {
            return Some([
                self.component(b, near[0], 1)?,
                self.component(b, near[1], 1)?,
            ]);
        }
        let v = [Self::unlimited(b, near[0])?, Self::unlimited(b, near[1])?];
        if [v[0] - near[0], v[1] - near[1]] == [1; 2] {
            // Prevents a start code.
            b.skip(1)?
        }
        Some(v)
    }
    fn h263_four(&mut self, b: &mut Bits) -> Option<()> {
        self.mb.kind = FOUR;
        self.mb.shape = Shape::Four;
        for n in 0..4 {
            let v = self.h263_vector(b, n, false)?;
            self.mb.vectors[0][n] = v;
            let i = self.corner(n);
            self.now.vectors[i] = v.map(|v| v as i16)
        }
        Some(())
    }
    /// Whether the B part of a pair has a vector, and its coded blocks.
    fn pair(&self, b: &mut Bits) -> Option<(usize, usize)> {
        let (vector, coded);
        if self.modes.pair < 3 {
            coded = b.flag()?;
            vector = !(self.modes.pair == 2 && coded) || !b.flag()?
        } else {
            let mut n = 1;
            while n < 5 && b.flag()? {
                n += 1
            }
            coded = n & 1 != 0;
            vector = n & 2 != 0
        }
        Some((vector as usize, if coded { b.get(6)? } else { 0 }))
    }
    pub fn h263_macroblock(&mut self, b: &mut Bits) -> Option<bool> {
        let (mut vectors, mut second) = (0, 0);
        let coded;
        let pair = self.modes.pair > 0;
        match self.head.kind {
            Kind::B => {
                let kind = loop {
                    let v = H263_B_TYPE.read(b)?;
                    if v != 12 {
                        break v;
                    }
                };
                coded = self.h263_bidirectional(b, kind)?;
            }
            Kind::I => {
                let bits = loop {
                    let v = INTRA_TYPE.read(b)?;
                    if v != 8 {
                        break v;
                    }
                };
                (coded, vectors, second) = self.h263_intra(b, bits & 3, bits & 4 != 0)?
            }
            _ => {
                let bits = loop {
                    if b.flag()? {
                        self.clean();
                        self.mb.kind = EMPTY;
                        if !self.modes.overlapped && !self.modes.filter {
                            self.mb.kind |= SKIPPED
                        }
                        return self.h263_end(b);
                    }
                    let v = INTER_TYPE.read(b)?;
                    if v != 20 {
                        break v;
                    }
                };
                if bits & 4 != 0 {
                    (coded, vectors, second) = self.h263_intra(b, bits & 3, bits & 8 != 0)?
                } else {
                    self.clean();
                    if pair && b.flag()? {
                        (vectors, second) = self.pair(b)?
                    }
                    coded = self.h263_luma(b, bits & 3)?;
                    if bits & 8 != 0 {
                        self.h263_step(b)?
                    }
                    if bits & 16 != 0 {
                        self.h263_four(b)?
                    } else {
                        self.mb.vectors[0][0] = self.h263_vector(b, 0, false)?
                    }
                }
            }
        }
        for _ in 0..2 * vectors {
            self.component(b, 0, 1)?;
        }
        for n in 0..6 {
            self.h263_block(b, n, coded >> (5 - n) & 1 != 0)?
        }
        if pair && second > 0 {
            self.drop_blocks(b, second)?
        }
        if self.modes.overlapped && !self.mb.intra && self.head.kind == Kind::P {
            self.look_ahead(b)
        }
        self.h263_end(b)
    }
    /// Coded luma blocks of a predicted macroblock.
    fn h263_luma(&self, b: &mut Bits, chroma: usize) -> Option<usize> {
        let v = LUMA.read(b)?;
        let v = if self.modes.second_table && chroma == 3 {
            v
        } else {
            v ^ 15
        };
        Some(v << 2 | chroma)
    }
    /// Returns coded blocks and what belongs to the B part of a pair.
    fn h263_intra(
        &mut self,
        b: &mut Bits,
        chroma: usize,
        step: bool,
    ) -> Option<(usize, usize, usize)> {
        self.mb.intra = true;
        self.mb.kind = INTRA;
        if self.modes.advanced {
            self.mb.ac = b.flag()?;
            if self.mb.ac {
                self.mb.from_left = b.flag()?
            }
        }
        let pair = self.modes.pair > 0;
        let (mut vectors, mut second) = (0, 0);
        if pair && b.flag()? {
            (vectors, second) = self.pair(b)?
        }
        let coded = LUMA.read(b)? << 2 | chroma;
        if step {
            self.h263_step(b)?
        }
        Some((coded, vectors + pair as usize, second))
    }
    fn h263_bidirectional(&mut self, b: &mut Bits, kind: usize) -> Option<usize> {
        self.fill([0; 2], false);
        self.fill([0; 2], true);
        let mut coded = 0;
        let step = matches!(kind, 2 | 5 | 8 | 11 | 14);
        if kind >= 13 {
            let chroma = H263_B_CHROMA.read(b)?;
            return Some(self.h263_intra(b, chroma, step)?.0);
        }
        self.clean();
        if kind % 3 != 0 {
            let chroma = H263_B_CHROMA.read(b)?;
            coded = self.h263_luma(b, chroma)?
        }
        if step {
            self.h263_step(b)?
        }
        if kind < 3 {
            self.h263_direct()?;
            return Some(coded);
        }
        self.mb.forward = kind / 3 != 2;
        self.mb.backward = kind / 3 != 1;
        for (list, used) in [self.mb.forward, self.mb.backward].into_iter().enumerate() {
            if used {
                let v = self.h263_vector(b, 0, list == 1)?;
                self.mb.vectors[list][0] = v;
                self.fill(v, list == 1)
            }
        }
        Some(coded)
    }
    fn h263_direct(&mut self) -> Option<()> {
        self.mb.forward = true;
        self.mb.backward = true;
        self.mb.shape = Shape::Four;
        let mut from = self.next.as_ref()?;
        if self.flavour == Flavour::H263(*b"U263") && from.intra {
            from = self.last.as_ref()?
        }
        let four = from.kinds[self.index()] & FOUR != 0;
        let [pp, pb] = self.head.times;
        for n in 0..4 {
            let v = from.vectors[self.corner(if four { n } else { 0 })];
            for k in 0..2 {
                let p = v[k] as i64;
                self.mb.vectors[0][n][k] = (p * pb / pp) as i32;
                self.mb.vectors[1][n][k] = (p * (pb - pp) / pp) as i32
            }
        }
        Some(())
    }
    fn h263_end(&self, b: &Bits) -> Option<bool> {
        let left = (b.data.len() * 8).checked_sub(b.pos)?;
        Some(b.peek(16) >> 16usize.saturating_sub(left) == 0)
    }
    fn escape(&self) -> Escape {
        if self.modes.flash {
            Escape::Flash
        } else {
            Escape::H263
        }
    }
    fn h263_block(&mut self, b: &mut Bits, n: usize, coded: bool) -> Option<()> {
        let intra = self.mb.intra;
        if !coded && !intra {
            return Some(());
        }
        let escape = self.escape();
        let q = if n < 4 {
            self.quant
        } else {
            self.chroma_quant()
        };
        let away = (q - 1) | 1;
        let c = &mut self.blocks[n];
        if !intra {
            self.mb.coded[n] = true;
            let start = b.pos;
            let scale = (2 * q, away);
            if !texture::read(b, c, &INTER_CODES, escape, &ZIGZAG, 0, scale)? {
                if !self.modes.second_table {
                    return None;
                }
                // Too many coefficients mean that the other table was used.
                b.pos = start;
                c.fill(0);
                texture::read(b, c, &ADVANCED, escape, &ZIGZAG, 0, scale)?.then_some(())?
            }
            return Some(());
        }
        if self.modes.advanced {
            if coded {
                let scan = match (self.mb.ac, self.mb.from_left) {
                    (false, _) => &ZIGZAG,
                    (true, true) => &FROM_LEFT,
                    (true, false) => &FROM_ABOVE,
                };
                texture::read(b, c, &ADVANCED, escape, scan, 0, (1, 0))?.then_some(())?
            }
            self.predict_advanced(n, 2 * q);
            texture::scale(&mut self.blocks[n], q, 0);
            return Some(());
        }
        let dc = match b.get(8)? as i32 {
            255 => 128,
            v => v,
        };
        if coded {
            let book: &Lookup = &INTER_CODES;
            texture::read(b, c, book, escape, &ZIGZAG, 1, (2 * q, away))?.then_some(())?
        }
        c[0] = 8 * dc;
        Some(())
    }
    /// Coefficients from the blocks around, by Annex I.
    fn predict_advanced(&mut self, n: usize, step: i32) {
        let (k, i) = self.place(n);
        let m = &mut self.memory[k];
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
    fn drop_blocks(&mut self, b: &mut Bits, coded: usize) -> Option<()> {
        let mut c = [0; 64];
        let escape = self.escape();
        for n in 0..6 {
            if coded >> (5 - n) & 1 != 0 {
                texture::read(b, &mut c, &INTER_CODES, escape, &ZIGZAG, 0, (1, 0))?.then_some(())?
            }
        }
        Some(())
    }
    /// Overlapped prediction wants to know the vectors of the next
    /// macroblock already.
    fn look_ahead(&mut self, b: &Bits) {
        if self.at[0] + 1 >= self.count[0] {
            return;
        }
        self.remember();
        let mut b = b.clone();
        let keep = self.mb.clone();
        self.at[0] += 1;
        self.mb = Macroblock::default();
        self.now.kinds[self.at[1] * self.count[0] + self.at[0]] = 0;
        let _ = self.preview(&mut b);
        let i = self.index();
        self.now.kinds[i] = self.mb.kind;
        self.at[0] -= 1;
        self.mb = keep
    }
    fn preview(&mut self, b: &mut Bits) -> Option<()> {
        let bits = loop {
            if b.flag()? {
                self.mb.kind = EMPTY;
                self.fill([0; 2], false);
                return Some(());
            }
            let v = INTER_TYPE.read(b)?;
            if v != 20 {
                break v;
            }
        };
        if bits & 4 != 0 {
            self.mb.kind = INTRA;
            return Some(());
        }
        LUMA.read(b)?;
        if bits & 8 != 0 {
            let n = match (self.modes.modified_quant, b.peek(1)) {
                (false, _) | (true, 1) => 2,
                _ => 6,
            };
            b.skip(n)?
        }
        if bits & 16 != 0 {
            self.h263_four(b)
        } else {
            let v = self.h263_vector(b, 0, false)?;
            self.fill(v, false);
            Some(())
        }
    }
}

#[test]
fn slice_address_bit_width_changes_only_after_a_boundary() {
    for (last, low, high) in [
        (48, 6, 7),
        (99, 7, 9),
        (396, 9, 11),
        (1584, 11, 13),
        (6336, 13, 14),
    ] {
        assert_eq!(address(last), low);
        assert_eq!(address(last + 1), high);
    }
}

#[test]
fn baseline_header_rejects_truncation_before_picture_commit() {
    let bytes = [0, 0, 128, 30, 8, 5, 0];
    let flavour = Flavour::H263(*b"H263");
    for end in 0..=50 {
        let mut d = Decoder::new(flavour);
        let mut b = Bits {
            end,
            ..Bits::new(&bytes)
        };
        let parsed = d.stream.h263(flavour, &mut d.modes, &mut d.head, &mut b);
        if end < 50 {
            assert!(parsed.is_none());
            assert_eq!(d.stream.pictures, 0);
        } else {
            assert_eq!(parsed, Some(true));
            assert_eq!(d.stream.size, [176, 144]);
            assert_eq!((d.head.kind, d.head.time, d.head.quant), (Kind::I, 7, 5));
            assert_eq!(b.pos, 50);
        }
    }
}
