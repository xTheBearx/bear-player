//! Resynchronisation markers and data-partitioned macroblocks.
use super::*;

impl Decoder {
    /// Look for the end of a part of the picture after each macroblock.
    pub(super) fn ends(&self, b: &mut Bits) -> bool {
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
        !self.order.next.as_ref().is_some_and(skipped)
    }
    /// The first macroblock of the next part if this one ends here, negative
    /// if that is unknown, or zero.
    fn next_part(&self, b: &mut Bits) -> i64 {
        if self.stream.bugs.padding && !self.stream.tools.resync {
            return 0;
        }
        let end = b.data.len() * 8;
        let blocks = self.count[0] * self.count[1];

        let Some(v) = self.skip_stuffing(b) else {
            return 0;
        };
        let pos = b.pos;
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

        self.marker_address(b, blocks, end)
    }

    fn skip_stuffing(&self, b: &mut Bits) -> Option<usize> {
        let mut v = b.peek(16);
        let kind = match self.head.kind {
            Kind::I => 1,
            Kind::P => 2,
            Kind::S => 4,
            Kind::B => 0,
        };
        // Stuffing may precede the marker.
        while v <= 0xff {
            if kind == 0 || v >> (8 - kind) != 1 || self.stream.tools.partitioned {
                break;
            }
            if b.pos + 8 + kind > b.end {
                return None;
            }
            b.pos += 8 + kind;
            v = b.peek(16)
        }

        Some(v)
    }
    fn marker_address(&self, b: &Bits, blocks: usize, end: usize) -> i64 {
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

            let have = if self.head.kind == Kind::I {
                self.first_intra(b, i, &mut p)?
            } else {
                self.first_inter(b, &mut p)?
            };
            if !have {
                break;
            }
            self.parts[i] = p;
            n += 1;
            self.advance()
        }
        Some(n)
    }

    fn first_intra(&mut self, b: &mut Bits, i: usize, p: &mut Part) -> Option<bool> {
        let bits = loop {
            if b.peek(19) == DC_MARKER {
                return Some(false);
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
        p.above = self.split_dc(b)?;
        Some(true)
    }
    fn first_inter(&mut self, b: &mut Bits, p: &mut Part) -> Option<bool> {
        let bits = loop {
            if b.peek(17) == MOTION_MARKER {
                return Some(false);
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
            self.part_motion(b, p, bits)?;
        }
        Some(true)
    }
    fn part_motion(&mut self, b: &mut Bits, p: &mut Part, bits: usize) -> Option<()> {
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

        Some(())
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
                self.part_texture(b, &mut p)?;
                self.quants[i] = self.quant as u8
            }
            self.parts[i] = p;
            self.advance()
        }
        Some(())
    }

    fn part_texture(&mut self, b: &mut Bits, p: &mut Part) -> Option<()> {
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
            self.split_intra(b, p, plain)?;
        } else {
            if p.kind & FOUR != 0 {
                self.mb.shape = Shape::Four
            }
            if p.kind & EMPTY != 0 && !p.global {
                self.mb.kind |= SKIPPED
            }
            self.residual(b, p.coded as usize, self.stream.tools.reversible)?
        }
        self.left -= 1;
        if self.left == 0 {
            return Some(true);
        }
        let more = self.next_part(b) != 0;
        let next = self.parts.get(i + 1).is_some_and(|p| p.coded > 0);
        Some(more && next)
    }

    fn split_intra(&mut self, b: &mut Bits, p: Part, plain: bool) -> Option<()> {
        self.mb.intra = true;
        self.mb.ac = p.ac;
        for n in 0..6 {
            let coded = p.coded >> (5 - n) & 1 != 0;
            let above = p.above >> (5 - n) & 1 != 0;
            self.intra_block(b, n, coded, (plain, Some(above)))?
        }
        Some(())
    }
}

#[test]
fn resync_marker_peek_preserves_address_bits_and_invalid_address_status() {
    let mut d = Decoder::new(Flavour::Mpeg4(*b"XVID"));
    d.count = [2, 2];
    for (byte, expected) in [(0xc0, 2), (0x80, -1)] {
        let bytes = [0x7f, 0, 0, byte, 0];
        let mut b = Bits::new(&bytes);
        assert_eq!(d.next_part(&mut b), expected);
        assert_eq!(b.pos, 0);
    }
    let mut b = Bits::new(&[0x7f]);
    assert_eq!(d.next_part(&mut b), 4);
}

#[test]
fn partition_markers_are_peeked_before_any_type_bits() {
    let mut d = Decoder::new(Flavour::Mpeg4(*b"XVID"));
    d.count = [1, 1];
    for (kind, marker, len) in [(Kind::I, DC_MARKER, 19), (Kind::P, MOTION_MARKER, 17)] {
        d.head.kind = kind;
        let bytes = ((marker as u32) << (32 - len)).to_be_bytes();
        let mut b = Bits::new(&bytes);
        assert_eq!(d.first_part(&mut b), Some(0));
        assert_eq!(b.pos, 0);
    }
}
