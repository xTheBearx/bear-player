//! Read raw, paired, tiled and differential macroblock flags.
use super::*;

const PAIR: [u8; 15] = [3, 5, 6, 9, 10, 12, 17, 18, 20, 24, 33, 34, 36, 40, 48];
// The six-bit tile VLC was checked against all 64 equivalent RAW masks
// on a 3x2 macroblock picture. Two-set-bit masks occur in numeric order.
pub(super) fn tile(b: &mut Bits) -> Option<u8> {
    if b.flag()? {
        return Some(0);
    }
    match b.get(3)? {
        0 => PAIR.get(b.get(4)?).copied(),
        1 => dense(b),
        code => Some(1 << (code - 2)),
    }
}

fn dense(b: &mut Bits) -> Option<u8> {
    match b.get(2)? {
        3 => Some(63),
        2 => {
            let i = b.get(3)?;
            if i >= 2 {
                Some(63 ^ (1 << (i - 2)))
            } else if i == 0 {
                Some(63 ^ PAIR.get(b.get(4)?)?)
            } else {
                None
            }
        }
        v => {
            let x = ((v << 4) | b.get(4)?) as u8;
            match x.count_ones() {
                2 => Some(x | 32),
                3 => Some(x),
                _ => None,
            }
        }
    }
}
fn group(
    b: &mut Bits,
    flags: &mut [bool],
    (start, step, count): (usize, usize, usize),
) -> Option<()> {
    if b.flag()? {
        for i in 0..count {
            flags[start + i * step] ^= b.flag()?
        }
    }
    Some(())
}

fn pairs(b: &mut Bits, flags: &mut [bool]) -> Option<()> {
    let first = flags.len() % 2;
    if first == 1 {
        flags[0] ^= b.flag()?
    }
    for pair in flags[first..].as_chunks_mut::<2>().0.iter_mut() {
        if b.flag()? {
            if b.flag()? {
                pair[0] ^= true;
                pair[1] ^= true
            } else {
                pair[b.get(1)?] ^= true
            }
        }
    }

    Some(())
}

fn tiles(b: &mut Bits, flags: &mut [bool], mw: usize, mh: usize) -> Option<()> {
    let (tw, th) = if mh.is_multiple_of(3) && !mw.is_multiple_of(3) {
        (2, 3)
    } else {
        (3, 2)
    };
    let (rx, ry) = (mw % tw, mh % th);
    for y in (ry..mh).step_by(th) {
        for x in (rx..mw).step_by(tw) {
            let mask = tile(b)?;
            for k in 0..6 {
                let slot = (y + k / tw) * mw + x + k % tw;
                flags[slot] ^= mask & (1 << k) != 0
            }
        }
    }
    for x in 0..rx {
        group(b, flags, (x, mw, mh))?
    }
    if ry != 0 && mw > rx {
        group(b, flags, (rx, 1, mw - rx))?
    }
    Some(())
}
fn differential(flags: &mut [bool], mw: usize, invert: bool) {
    for i in 0..flags.len() {
        let pred = if i == 0 {
            invert
        } else if i < mw {
            flags[i - 1]
        } else if i.is_multiple_of(mw) {
            flags[i - mw]
        } else if flags[i - 1] == flags[i - mw] {
            flags[i - 1]
        } else {
            invert
        };
        flags[i] ^= pred;
    }
}
// None denotes RAW coding, which stores the flags inside macroblocks.
type Flags = Option<Vec<bool>>;
pub(super) fn bitplane(b: &mut Bits, mw: usize, mh: usize) -> Option<Flags> {
    let invert = b.flag()?;
    let (mode, diff) = match b.get(2)? {
        0 if b.flag()? => (2, true),
        0 if b.flag()? => (3, true),
        0 => return Some(None),
        1 => (b.get(1)?, false),
        n => (n, false),
    };
    let mut flags = vec![invert && !diff; mw * mh];

    read_flags(b, &mut flags, mode, (mw, mh))?;
    if diff {
        differential(&mut flags, mw, invert);
    }
    Some(Some(flags))
}

fn read_flags(
    b: &mut Bits,
    flags: &mut [bool],
    mode: usize,
    (mw, mh): (usize, usize),
) -> Option<()> {
    match mode {
        0 => {
            for y in 0..mh {
                group(b, flags, (y * mw, 1, mw))?
            }
        }
        1 => {
            for x in 0..mw {
                group(b, flags, (x, mw, mh))?
            }
        }
        2 => pairs(b, flags)?,
        _ => tiles(b, flags, mw, mh)?,
    }
    Some(())
}
