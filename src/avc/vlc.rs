// Variable length residual blocks, ITU-T H.264 section 9.2.
use super::read::Reader;
use crate::bits::Bits;
use std::sync::LazyLock;

/// Two-level lookup table. Entries hold a value and a code length, or the
/// index of a second table when the length is above eight.
struct Table {
    first: [(u8, u8); 256],
    rest: Vec<[(u8, u8); 256]>,
}
impl Table {
    fn new(mut decode: impl FnMut(&[u8]) -> Option<(u8, u8)>) -> Self {
        let mut t = Self {
            first: [(0, 0); 256],
            rest: vec![],
        };
        for i in 0..256 {
            let full: Vec<_> = (0..256)
                .map(|j| decode(&[i as u8, j as u8, 0, 0]).unwrap_or((0, 0)))
                .collect();
            if full.iter().all(|&v| v == full[0]) && full[0].1 <= 8 {
                t.first[i] = full[0];
                continue;
            }
            t.first[i] = (t.rest.len() as u8, 9);
            t.rest.push(full.try_into().unwrap())
        }
        t
    }
    #[inline(always)]
    fn read(&self, r: &mut Reader) -> Option<usize> {
        let word = r.word();
        let (mut value, mut len) = self.first[(word >> 56) as usize];
        if len > 8 {
            (value, len) = self.rest.get(value as usize)?[(word >> 48) as usize & 255]
        }
        if len == 0 {
            return None;
        }
        r.pos += len as usize;
        Some(value as usize)
    }
}
struct Tables {
    /// Coefficient counts for four neighbour averages, 4:2:0 and 4:2:2 DC.
    /// Values hold 4 * count + trailing ones.
    counts: [Table; 6],
    zeros: [Vec<Table>; 3],
    runs: Vec<Table>,
}

fn book(n: usize) -> Table {
    Table::new(|b| {
        let mut bits = Bits::new(b);
        let v = bits.code(n)?;
        (bits.pos <= 16).then_some((v as u8, bits.pos as u8))
    })
}
// Tables given as (length, code) pairs.
fn pairs(list: &[(u8, u8)]) -> Table {
    Table::new(move |b| {
        let word = u16::from_be_bytes([b[0], b[1]]);
        list.iter()
            .position(|&(n, code)| n > 0 && word >> (16 - n) == code as u16)
            .map(|i| (i as u8, list[i].0))
    })
}
const WIDE: [[(u8, u8); 4]; 9] = [
    [(1, 1), (0, 0), (0, 0), (0, 0)],
    [(7, 15), (2, 1), (0, 0), (0, 0)],
    [(7, 14), (7, 13), (3, 1), (0, 0)],
    [(9, 7), (7, 12), (7, 11), (5, 1)],
    [(9, 6), (9, 5), (7, 10), (6, 1)],
    [(10, 7), (10, 6), (9, 4), (7, 9)],
    [(11, 7), (11, 6), (10, 5), (7, 8)],
    [(12, 7), (12, 6), (11, 5), (10, 4)],
    [(13, 7), (12, 5), (12, 4), (11, 4)],
];
const ZEROS: [&[(u8, u8)]; 7] = [
    &[
        (1, 1),
        (3, 2),
        (3, 3),
        (4, 2),
        (4, 3),
        (4, 1),
        (5, 1),
        (5, 0),
    ],
    &[(3, 0), (2, 1), (3, 1), (3, 4), (3, 5), (3, 6), (3, 7)],
    &[(3, 0), (3, 1), (2, 1), (2, 2), (3, 6), (3, 7)],
    &[(3, 6), (2, 0), (2, 1), (2, 2), (3, 7)],
    &[(2, 0), (2, 1), (2, 2), (2, 3)],
    &[(2, 0), (2, 1), (1, 1)],
    &[(1, 0), (1, 1)],
];
static TABLES: LazyLock<Tables> = LazyLock::new(|| Tables {
    counts: [
        book(29),
        book(30),
        book(31),
        book(32),
        book(33),
        pairs(WIDE.as_flattened()),
    ],
    zeros: [
        (34..49).map(book).collect(),
        (49..52).map(book).collect(),
        ZEROS.map(pairs).into(),
    ],
    runs: (52..59).map(book).collect(),
});

/// A level suffix uses a special width for long unary prefixes.
#[inline(always)]
fn level_code(r: &mut Reader, suffix: usize) -> Option<i32> {
    let word = r.word();
    let prefix = word.leading_zeros() as usize;
    if prefix > 25 {
        return None;
    }
    let size = match prefix {
        14 if suffix == 0 => 4,
        0..15 => suffix,
        _ => prefix - 3,
    };
    r.pos += prefix + 1;
    let mut code = ((prefix.min(15) << suffix) as u32 + r.get(size)) as i32;
    if prefix >= 15 && suffix == 0 {
        code += 15
    }
    if prefix >= 16 {
        code += (1 << (prefix - 3)) - 4096
    }
    Some(code)
}

#[inline(always)]
fn read_levels(r: &mut Reader, n: usize, ones: usize) -> Option<[i32; 16]> {
    let mut levels = [0i32; 16];
    let signs = r.get(ones);
    for (i, v) in levels[..ones].iter_mut().enumerate() {
        *v = 1 - 2 * (signs >> (ones - 1 - i) & 1) as i32
    }
    let mut suffix = usize::from(n > 10 && ones < 3);
    for (i, level) in levels[..n].iter_mut().enumerate().skip(ones) {
        let mut code = level_code(r, suffix)?;
        if i == ones && ones < 3 {
            code += 2
        }
        let size = (code >> 1) + 1;
        let sign = -(code & 1);
        *level = (size ^ sign) - sign;
        suffix = suffix.max(1);
        if suffix < 6 && size > 3 << (suffix - 1) {
            suffix += 1
        }
    }
    Some(levels)
}

#[inline(always)]
fn zero_count(tables: &Tables, r: &mut Reader, n: usize, max: usize) -> Option<usize> {
    if n == max {
        return Some(0);
    }
    let group = match max {
        4 => 1,
        8 => 2,
        _ => 0,
    };
    tables.zeros[group][n - 1].read(r)
}

#[inline(always)]
fn emit(
    r: &mut Reader,
    levels: &[i32],
    max: usize,
    mut put: impl FnMut(usize, i32),
) -> Option<usize> {
    let n = levels.len();
    let tables = &*TABLES;
    let mut zeros = zero_count(tables, r, n, max)?;
    let mut at = n - 1 + zeros;
    if at >= max {
        return None;
    }
    for &v in &levels[..n - 1] {
        put(at, v);
        let mut run = 0;
        if zeros > 0 {
            run = tables.runs[zeros.min(7) - 1].read(r)?;
            zeros = zeros.checked_sub(run)?
        }
        at -= run + 1
    }
    put(at, levels[n - 1]);
    Some(n)
}

/// Read one block. `around` is the predicted coefficient count, or 17 and 18
/// for chroma DC blocks with four and eight coefficients. `put` receives scan
/// positions and levels. Returns the coefficient count.
#[inline(always)]
pub fn block(
    r: &mut Reader,
    around: usize,
    max: usize,
    put: impl FnMut(usize, i32),
) -> Option<usize> {
    const BOOK: [u8; 19] = [0, 0, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3, 3, 4, 5];
    let tables = &*TABLES;
    let token = tables.counts[BOOK[around] as usize].read(r)?;
    if token == 0 {
        return Some(0);
    }
    let (n, ones) = (token / 4, token % 4);
    if n > max {
        return None;
    }
    let levels = read_levels(r, n, ones)?;
    emit(r, &levels[..n], max, put)
}

#[test]
fn wide_chroma_tables() {
    let bits = |text: &str| {
        let mut out: Vec<u8> = text
            .as_bytes()
            .chunks(8)
            .map(|c| c.iter().fold(0, |v, &b| v * 2 + (b - b'0')) << (8 - c.len()))
            .collect();
        out.resize(out.len() + super::read::PAD, 0);
        out
    };
    // The zero counts of 4:2:2 chroma DC blocks use every code word.
    for t in &TABLES.zeros[2] {
        assert!(t.rest.is_empty() && t.first.iter().all(|v| v.1 > 0))
    }
    // Two coefficients with two trailing ones, 1 and -1, after one zero.
    let data = bits("001010110");
    let mut r = Reader::new(&data);
    let mut out = [0; 8];
    assert_eq!(block(&mut r, 18, 8, |i, v| out[i] = v), Some(2));
    assert_eq!((out, r.pos), ([0, -1, 1, 0, 0, 0, 0, 0], 8));
}
