//! Picture configuration, header fields and slice counts for MS-MPEG4 and WMV.
use super::*;

impl State {
    fn intra_header(&mut self, b: &mut Bits, version: u8, rows: usize) -> Option<()> {
        let code = b.get(5)?;
        self.slice = if version == 1 {
            (1..=rows).contains(&code).then_some(code)?
        } else {
            rows / code.checked_sub(22).filter(|&n| n > 0)?
        };
        // With more slices than rows only the first one exists.
        if self.slice == 0 {
            self.slice = rows
        }
        if version == 4 {
            b.skip(5)?;
            self.rate = b.get(11)? * 1024;
            self.alternates = b.flag()?
        }

        Some(())
    }
    fn inter_tables(&mut self, b: &mut Bits, [mw, mh]: [usize; 2], quant: i32) -> Option<()> {
        let w = &mut self.windows;
        w.map = skipped(b, mw, mh)?;
        let choice = third(b)?;
        let group = (quant as usize - 1) / 10;
        self.type_book = 103 + (group.min(2) + 3 - choice) % 3;
        w.smooth = w.cubic && b.flag()?;
        w.split = Some(0);
        if w.splits {
            // Otherwise macroblocks tell.
            w.split = if b.flag()? { Some(third(b)?) } else { None }
        }

        Some(())
    }
}

fn sparse(b: &Bits, count: [usize; 2]) -> bool {
    8 * (8 * b.data.len()).saturating_sub(b.pos) < count[0] * count[1]
}
impl Decoder {
    pub fn ms_configure(&mut self, data: &[u8]) {
        let read = || {
            let mut b = Bits::new(data.get(..4)?);
            b.skip(5)?;
            let rate = b.get(11)? * 1024;
            let mut w = Windows::default();
            for v in [
                &mut w.cubic,
                &mut w.filter,
                &mut w.splits,
                &mut w.other_intra,
                &mut w.choose_vector,
                &mut w.local,
            ] {
                *v = b.flag()?
            }
            Some((rate, w, b.get(3)?))
        };
        if self.flavour == Flavour::Microsoft(5)
            && let Some((rate, w, slices)) = read()
        {
            self.ms.rate = rate;
            self.modes.filter = w.filter;
            self.ms.windows = w;
            self.stream.slices = slices.max(1)
        }
    }
    pub fn ms_packet(&mut self, m: &mut Media, data: &[u8], version: u8) -> Option<bool> {
        let mut b = Bits::new(data);
        b.end += SLACK;
        self.size = self.stream.size;
        let count = self.size.map(|v| v.div_ceil(16));
        if version == 5 {
            if !self.windows_header(&mut b)? {
                return Some(false);
            }
        } else {
            if sparse(&b, count) {
                return None;
            }
            self.ms_header(&mut b, version)?
        }
        self.transform = if version == 5 {
            Transform::Windows
        } else {
            Transform::Common
        };
        self.stream.ready = true;
        self.stream.pictures += 1;

        self.decode_with(m, &mut b, |d, b| d.ms_picture(b, version, count))
    }
    fn ms_picture(&mut self, b: &mut Bits, version: u8, count: [usize; 2]) -> Option<()> {
        let s = &mut self.ms;
        s.lengths = None;
        s.coded.clear();
        s.coded.resize(self.memory[0].dc.len(), false);

        if version == 5 {
            if self.windows_tables(b)? {
                return self.other_intra(b);
            }
            if sparse(b, count) && self.head.kind == Kind::I {
                return None;
            }
        }
        self.ms_slices(b, version)
    }
    fn ms_slices(&mut self, b: &mut Bits, version: u8) -> Option<()> {
        while self.at[1] < self.count[1] {
            self.ms_slice(b, version)?;
            if b.pos > b.data.len() * 8 {
                return None;
            }
            if version < 4 {
                self.forget()
            }
        }
        if version < 4 && self.head.kind == Kind::I {
            self.extra(b, version)
        }
        Some(())
    }
    fn ms_picture_type(&mut self, b: &mut Bits, version: u8) -> Option<()> {
        if version == 1 {
            (b.get(32)? == 0x100).then_some(())?;
            b.skip(5)?
        }
        self.head.kind = match b.get(2)? {
            0 => Kind::I,
            1 => Kind::P,
            _ => return None,
        };
        self.head.quant = b.get(5)? as i32;
        (self.head.quant > 0).then_some(())
    }
    /// Pictures of versions 1 to 4.
    fn ms_header(&mut self, b: &mut Bits, version: u8) -> Option<()> {
        self.ms_picture_type(b, version)?;
        let rows = self.size[1].div_ceil(16);
        let s = &mut self.ms;
        let intra = self.head.kind == Kind::I;
        s.directed = false;
        if intra {
            s.intra_header(b, version, rows)?;
        } else {
            if s.slice == 0 {
                s.slice = rows
            }
            s.skips = version == 1 || b.flag()?
        }

        s.select_books(b, version, intra)?;
        let [w, h] = self.size;
        s.directed = version == 4 && !intra && w * h < 320 * 240 && s.rate <= 128 * 1024;
        self.head.low = intra || s.alternates && !self.head.low;
        Some(())
    }
    /// Follows intra pictures up to version 3.
    fn extra(&mut self, b: &mut Bits, version: u8) {
        let left = (b.data.len() * 8) as i64 - b.pos as i64;
        let need = if version == 3 { 17 } else { 16 };
        if left < need {
            self.ms.alternates = false
        } else if left < need + 8 {
            let _ = b.skip(16);
            self.ms.alternates = version == 3 && b.flag() == Some(true)
        }
    }
    /// The first header of version 5. Returns whether there is a picture.
    fn windows_header(&mut self, b: &mut Bits) -> Option<bool> {
        self.head.kind = if b.flag()? { Kind::P } else { Kind::I };
        if self.head.kind == Kind::I {
            b.skip(7)?
        }
        self.head.quant = b.get(5)? as i32;
        (self.head.quant > 0).then_some(())?;
        let [w, h] = self.size.map(|v| v.div_ceil(16));
        self.ms.slice = (h / self.stream.slices.max(1)).max(1);
        self.ms.directed = false;
        if self.head.kind == Kind::P && b.peek(1) != 0 {
            // All rows or columns may be skipped.
            let mut b = b.clone();
            let n = if b.get(2)? == 3 { w } else { h };
            for _ in 0..n {
                if !b.flag()? {
                    return Some(true);
                }
            }
            return Some(false);
        }
        Some(true)
    }
    /// Returns whether the picture is of the other intra kind.
    fn windows_tables(&mut self, b: &mut Bits) -> Option<bool> {
        let intra = self.head.kind == Kind::I;
        let s = &mut self.ms;
        let w = &mut s.windows;
        w.smooth = false;
        w.shift = false;
        w.map.clear();
        if intra {
            self.head.low = true;
            if w.other_intra && b.flag()? {
                return Some(true);
            }
        } else {
            s.inter_tables(b, self.count, self.head.quant)?;
        }
        s.local = s.windows.local && b.flag()?;
        if !s.local {
            let first = third(b)?;
            s.books = [if intra { third(b)? } else { first }, first]
        }
        s.dc_book = b.get(1)?;
        if !intra {
            s.vector_book = b.get(1)?;
            self.head.low = !self.head.low
        }
        Some(false)
    }
}
/// Which macroblocks a picture skips.
fn skipped(b: &mut Bits, mw: usize, mh: usize) -> Option<Vec<bool>> {
    let mode = b.get(2)?;
    if mode == 0 {
        return Some(vec![]);
    }
    let mut map = vec![false; mw * mh];
    let (groups, n) = if mode == 3 { (mw, mh) } else { (mh, mw) };
    for g in 0..groups {
        let all = mode > 1 && b.flag()?;
        for i in 0..n {
            let at = if mode == 3 { i * mw + g } else { g * mw + i };
            map[at] = all || b.flag()?
        }
    }
    Some(map)
}

#[test]
fn version_two_slice_count_uses_rows_and_rejects_zero_divisor() {
    let mut d = Decoder::new(Flavour::Microsoft(2));
    d.size = [64, 80];
    let mut b = Bits::new(&[0x0b, 0x80]);
    d.ms_header(&mut b, 2).unwrap();
    assert_eq!(d.ms.slice, 2);
    assert_eq!((b.pos, d.head.quant), (12, 5));
    assert!(d.ms_header(&mut Bits::new(&[0x0b, 0x60]), 2).is_none());
}
