//! H.263 baseline, extended, Intel and Spark picture headers.
use super::*;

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
    pub(super) fn extra(b: &mut Bits) -> Option<()> {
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

        self.size = Self::flash_size(b)?;
        let kind = b.get(2)?;
        v.kind = if kind == 0 { Kind::I } else { Kind::P };
        m.disposable = kind > 1;
        b.skip(1)?;
        v.quant = b.get(5)? as i32;
        Self::extra(b)
    }

    fn flash_size(b: &mut Bits) -> Option<[usize; 2]> {
        Some(match b.get(3)? {
            0 => [b.get(8)?, b.get(8)?],
            1 => [b.get(16)?, b.get(16)?],
            2 => [352, 288],
            3 => [176, 144],
            4 => [128, 96],
            5 => [320, 240],
            6 => [160, 120],
            _ => return None,
        })
    }
    fn intel(&mut self, m: &mut Modes, v: &mut Vop, b: &mut Bits) -> Option<()> {
        *m = Modes::default();
        (b.get(22)? == 32).then_some(())?;
        v.time = b.get(8)? as i64;
        (b.get(2)? == 2).then_some(())?;
        b.skip(3)?;
        let format = b.get(3)?;
        if matches!(format, 0 | 6) {
            return None;
        }
        v.kind = if b.flag()? { Kind::P } else { Kind::I };
        m.long = b.flag()?;
        (!b.flag()?).then_some(())?;
        m.overlapped = b.flag()?;
        m.pair = b.get(1)? as u8;

        self.intel_format(m, b, format)?;
        v.quant = b.get(5)? as i32;
        b.skip(1)?;
        if m.pair > 0 {
            b.skip(5)?
        }
        Self::extra(b)
    }

    fn intel_format(&mut self, m: &mut Modes, b: &mut Bits, mut format: usize) -> Option<()> {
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

        Some(())
    }
    fn shape(aspect: usize, b: &mut Bits) -> Option<(usize, usize)> {
        Some(match aspect {
            15 => (b.get(8)?, b.get(8)?),
            i => ASPECTS.get(i).copied().unwrap_or((1, 1)),
        })
    }

    fn standard_start(b: &mut Bits) -> Option<()> {
        b.pos = b.pos.next_multiple_of(8);
        let from = b.pos / 8;
        let start = b.data.get(from..)?.windows(3);
        let at = start
            .take(1 << 16)
            .position(|w| w[..2] == [0, 0] && w[2] & 0xfc == 0x80)?;
        b.pos = (from + at) * 8 + 22;

        Some(())
    }
    fn standard(&mut self, m: &mut Modes, v: &mut Vop, b: &mut Bits) -> Option<()> {
        Self::standard_start(b)?;
        // Times have eight bits, which go on from the last ones.
        let last = v.time;
        let count = b.get(8)? as i64;
        let time = last + ((count - last + 128) & 255) - 128;
        (b.get(2)? == 2).then_some(())?;
        b.skip(3)?;
        let format = b.get(3)?;
        if format < 6 {
            self.baseline_format(m, v, b, format)?;
        } else {
            self.extended_format(m, v, b, format)?;
        }
        if m.pair > 0 {
            b.skip(5 + 2 * m.clock as usize)?
        }

        self.h263_time(v, last, time);
        Self::extra(b)?;
        if m.sliced {
            (b.flag()?).then_some(())?;
            let blocks = self.size[0].div_ceil(16) * self.size[1].div_ceil(16);
            b.skip(address(blocks))?;
            (b.flag()?).then_some(())?
        }
        Some(())
    }

    fn baseline_format(
        &mut self,
        m: &mut Modes,
        v: &mut Vop,
        b: &mut Bits,
        format: usize,
    ) -> Option<()> {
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
        self.rate = [30000, 1001];
        Some(())
    }

    fn h263_time(&mut self, v: &mut Vop, last: i64, time: i64) {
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
    }
    fn extended_format(
        &mut self,
        m: &mut Modes,
        v: &mut Vop,
        b: &mut Bits,
        mut format: usize,
    ) -> Option<()> {
        let update = b.get(3)?;
        if update == 1 {
            format = Self::extended_modes(m, b)?;
        } else if update != 0 {
            return None;
        }
        Self::extended_picture(m, v, b)?;
        if update == 1 {
            self.extended_size(m, b, format)?;
        }
        if m.clock {
            b.skip(2)?
        }
        if update == 1 {
            Self::extended_flags(m, v, b)?;
        }
        v.quant = b.get(5)? as i32;
        Some(())
    }

    fn extended_flags(m: &Modes, v: &Vop, b: &mut Bits) -> Option<()> {
        if m.unlimited && !b.flag()? {
            b.skip(1)?
        }
        if m.sliced {
            b.skip(2)?
        }
        if v.kind == Kind::B {
            b.skip(8)?
        }
        Some(())
    }

    fn extended_picture(m: &mut Modes, v: &mut Vop, b: &mut Bits) -> Option<()> {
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
        Some(())
    }
    fn extended_modes(m: &mut Modes, b: &mut Bits) -> Option<usize> {
        let format = b.get(3)?;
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
        (!arithmetic).then_some(())?;
        Some(format)
    }
    fn extended_size(&mut self, m: &Modes, b: &mut Bits, format: usize) -> Option<()> {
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

        Some(())
    }
}
