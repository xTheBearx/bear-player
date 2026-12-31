//! H.263 with the annexes of its later versions, and Sorenson Spark.
use super::{headers::ASPECTS, tables::*, texture::Escape, *};
use crate::bits::Lookup;
mod coefficients;
mod preview;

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

mod header;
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

fn group_marker(b: &mut Bits) -> Option<()> {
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

    Some(())
}
pub(super) fn unstuffed(b: &mut Bits, book: &Lookup, stuff: usize) -> Option<usize> {
    loop {
        let v = book.read(b)?;
        if v != stuff {
            return Some(v);
        }
    }
}
pub(super) fn inter_type(b: &mut Bits) -> Option<Option<usize>> {
    loop {
        if b.flag()? {
            return Some(None);
        }
        let v = INTER_TYPE.read(b)?;
        if v != 20 {
            return Some(Some(v));
        }
    }
}
impl Decoder {
    /// The header of a group of blocks or a slice.
    pub fn group(&mut self, b: &mut Bits) -> Option<()> {
        group_marker(b)?;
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
        let pair = self.modes.pair > 0;
        let (coded, vectors, second) = match self.head.kind {
            Kind::B => {
                let kind = unstuffed(b, &H263_B_TYPE, 12)?;
                (self.h263_bidirectional(b, kind)?, 0, 0)
            }
            Kind::I => {
                let bits = unstuffed(b, &INTRA_TYPE, 8)?;
                self.h263_intra(b, bits & 3, bits & 4 != 0)?
            }
            _ => {
                let Some(bits) = inter_type(b)? else {
                    self.clean();
                    self.mb.kind = EMPTY;
                    if !self.modes.overlapped && !self.modes.filter {
                        self.mb.kind |= SKIPPED
                    }
                    return self.h263_end(b);
                };
                if bits & 4 != 0 {
                    self.h263_intra(b, bits & 3, bits & 8 != 0)?
                } else {
                    self.h263_predict(b, bits, pair)?
                }
            }
        };
        self.h263_finish(b, coded, vectors, second)
    }
    fn h263_finish(
        &mut self,
        b: &mut Bits,
        coded: usize,
        vectors: usize,
        second: usize,
    ) -> Option<bool> {
        let pair = self.modes.pair > 0;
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

    fn h263_predict(
        &mut self,
        b: &mut Bits,
        bits: usize,
        pair: bool,
    ) -> Option<(usize, usize, usize)> {
        let (mut vectors, mut second) = (0, 0);
        self.clean();
        if pair && b.flag()? {
            (vectors, second) = self.pair(b)?
        }
        let coded = self.h263_luma(b, bits & 3)?;
        if bits & 8 != 0 {
            self.h263_step(b)?
        }
        if bits & 16 != 0 {
            self.h263_four(b)?
        } else {
            self.mb.vectors[0][0] = self.h263_vector(b, 0, false)?
        }

        Some((coded, vectors, second))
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

        self.h263_lists(b, kind)?;
        Some(coded)
    }
    fn h263_lists(&mut self, b: &mut Bits, kind: usize) -> Option<()> {
        self.mb.forward = kind / 3 != 2;
        self.mb.backward = kind / 3 != 1;
        for (list, used) in [self.mb.forward, self.mb.backward].into_iter().enumerate() {
            if used {
                let v = self.h263_vector(b, 0, list == 1)?;
                self.mb.vectors[list][0] = v;
                self.fill(v, list == 1)
            }
        }

        Some(())
    }
    fn h263_direct(&mut self) -> Option<()> {
        self.mb.forward = true;
        self.mb.backward = true;
        self.mb.shape = Shape::Four;
        let mut from = self.order.next.as_ref()?;
        if self.flavour == Flavour::H263(*b"U263") && from.intra {
            from = self.order.last.as_ref()?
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

#[test]
fn group_marker_needs_room_for_quantizer() {
    let mut b = Bits::new(&[0, 0, 0x20, 0]);
    assert_eq!(group_marker(&mut b), Some(()));
    assert_eq!(b.pos, 19);
    let mut b = Bits::new(&[0, 0, 0x10, 0]);
    assert_eq!(group_marker(&mut b), None);
    assert_eq!(b.pos, 19);
}
