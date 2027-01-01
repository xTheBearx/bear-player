//! Microsoft run-level codes and explicit escape lengths.
use super::*;
/// Lengths of levels and runs, which stay the same in the whole picture.
fn widths(b: &mut Bits, quant: i32) -> Option<(usize, usize)> {
    let mut n;
    if quant < 8 {
        n = b.get(3)?;
        if n == 0 {
            n = 8 + b.get(1)?
        }
    } else {
        n = 2;
        while n < 8 && !b.flag()? {
            n += 1
        }
    }
    Some((n, 3 + b.get(2)?))
}

impl Reader<'_> {
    fn explicit(
        &self,
        b: &mut Bits,
        lengths: &mut Option<(usize, usize)>,
    ) -> Option<(i32, usize, bool, bool)> {
        let last = b.flag()?;
        let (run, level) = if self.version < 4 {
            let run = b.get(6)?;
            let v = b.get(8)? as i32;
            (run, v - (v & 128) * 2)
        } else {
            let (n, runs) = match *lengths {
                Some(l) => l,
                None => *lengths.insert(widths(b, self.quant)?),
            };
            let run = b.get(runs)?;
            let negative = b.flag()?;
            let level = b.get(n)? as i32;
            (run, if negative { -level } else { level })
        };
        // A zero escape still uses the negative quantizer offset.
        Some((level.abs(), run, last, level <= 0))
    }

    fn coefficient(
        &self,
        b: &mut Bits,
        lengths: &mut Option<(usize, usize)>,
    ) -> Option<(i32, usize, bool, bool)> {
        let e = Entry(self.book.read(b)?);
        if e.level() != 0 {
            return Some((e.level(), e.run(), e.last(), b.flag()?));
        }
        let (level, run, last) = if self.version > 1 && b.flag()? {
            let e = Entry(self.book.read(b)?);
            (e.level() > 0).then_some(())?;
            (e.level() + e.top(), e.run(), e.last())
        } else if self.version > 1 && b.flag()? {
            let e = Entry(self.book.read(b)?);
            let run = e.run() + e.reach() + self.from.1 - 1;
            (e.level() > 0).then_some(())?;
            (e.level(), run, e.last())
        } else {
            return self.explicit(b, lengths);
        };
        Some((level, run, last, b.flag()?))
    }
}

pub(super) fn read(
    b: &mut Bits,
    c: &mut Block,
    how: Reader,
    lengths: &mut Option<(usize, usize)>,
) -> Option<()> {
    let mut i = how.from.0;
    let (factor, away) = how.scale;
    loop {
        let (level, run, last, minus) = how.coefficient(b, lengths)?;
        i += run;
        if i > 63 {
            // Encoders wrote too many, and other players do not mind.
            return (b.pos <= b.data.len() * 8).then_some(());
        }
        let v = level * factor + away;
        c[how.scan[i] as usize] = if minus { -v } else { v };
        if last {
            return Some(());
        }
        i += 1
    }
}

#[test]
fn escape_zero_has_negative_offset_and_following_runs_reuse_widths() {
    let how = Reader {
        version: 4,
        quant: 6,
        book: &RUNS[0],
        scan: &WMV_INTRA,
        from: (1, 1),
        scale: (1, 0),
    };
    let mut lengths = None;
    // First escape uses two level bits, three run bits and no sign extension.
    let mut first = Bits::new(&[0b1010_0010, 0b1000_0000]);
    assert_eq!(
        how.explicit(&mut first, &mut lengths),
        Some((0, 5, true, true))
    );
    assert_eq!((first.pos, lengths), (12, Some((2, 3))));
    let mut next = Bits::new(&[0b0011_1110]);
    assert_eq!(
        how.explicit(&mut next, &mut lengths),
        Some((3, 3, false, true))
    );
    assert_eq!(next.pos, 7);
}

#[test]
fn high_quant_escape_width_terminates_at_eight_without_stop_bit() {
    let mut bits = Bits::new(&[3]);
    assert_eq!(widths(&mut bits, 8), Some((8, 6)));
    assert_eq!(bits.pos, 8);
}
