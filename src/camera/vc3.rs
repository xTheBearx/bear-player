//! VC-3 after SMPTE ST 2019-1, known as Avid DNxHD and DNxHR.
use super::{Band, Reader, Shape, Strip, crew, dct, each};
use crate::{Media, color::Chroma, demux::number};
use std::sync::{
    LazyLock,
    atomic::{AtomicUsize, Ordering},
};

/// A prefix code whose words of one length follow each other.
struct Book {
    /// Symbol and length for every beginning of eleven bits.
    short: Vec<(u16, u8)>,
    /// End of the words of each length, aligned to 16 bits, and the place of
    /// the first symbol less the first word.
    ends: [u32; 17],
    bases: [i32; 17],
    symbols: Vec<u16>,
}
const SHORT: usize = 11;
impl Book {
    fn new(counts: &[u16], symbols: Vec<u16>) -> Self {
        let mut b = Self {
            short: vec![],
            ends: [0; 17],
            bases: [0; 17],
            symbols,
        };
        let (mut word, mut place) = (0u32, 0);
        for n in 1..=16 {
            word *= 2;
            b.bases[n] = place - word as i32;
            word += counts[n - 1] as u32;
            place += counts[n - 1] as i32;
            b.ends[n] = word << (16 - n)
        }
        b.short = (0..1 << SHORT)
            .map(|i| b.long((i as u64) << (64 - SHORT)))
            .map(|(s, n)| if n as usize > SHORT { (0, 0) } else { (s, n) })
            .collect();
        b
    }
    fn long(&self, word: u64) -> (u16, u8) {
        let top = (word >> 48) as u32;
        for n in 1..=16 {
            if top < self.ends[n] {
                let i = self.bases[n] + (top >> (16 - n)) as i32;
                return (self.symbols[i as usize], n as u8);
            }
        }
        (u16::MAX, 16)
    }
    #[inline(always)]
    fn read(&self, word: u64) -> (u16, u32) {
        let (s, n) = self.short[(word >> (64 - SHORT)) as usize];
        if n > 0 {
            return (s, n as u32);
        }
        let (s, n) = self.long(word);
        (s, n as u32)
    }
}
/// The tables of the standard. Weights stand in the order of the scan.
struct Tables {
    weights: Vec<[u8; 64]>,
    /// Number of bits of a difference between first coefficients.
    dc: Vec<Book>,
    /// Level times four, two for a run and one for more bits of the level.
    ac: Vec<Book>,
    run: Vec<Book>,
}
static TABLES: LazyLock<Tables> = LazyLock::new(|| {
    let mut t = Tables {
        weights: vec![],
        dc: vec![],
        ac: vec![],
        run: vec![],
    };
    for line in include_str!("vc3.txt").lines() {
        let (kind, rest) = line.split_once(' ').unwrap();
        let list = |s: &str| -> Vec<u16> {
            let list = s.split_whitespace();
            list.map(|v| u16::from_str_radix(v, 16).unwrap()).collect()
        };
        let book = || {
            let (counts, symbols) = rest.split_once(':').unwrap();
            Book::new(&list(counts), list(symbols))
        };
        match kind {
            "weight" => {
                let w = list(rest);
                t.weights.push(std::array::from_fn(|i| w[i] as u8))
            }
            "dc" => t.dc.push(book()),
            "ac" => t.ac.push(book()),
            _ => t.run.push(book()),
        }
    }
    t
});
/// Width of a picture and size of its data, zero if any is possible, and the
/// tables used by one compression identifier.
struct Kind {
    id: usize,
    w: usize,
    /// Bytes of one field or whole picture.
    unit: usize,
    /// Bytes for 255 macroblocks if the picture can have any size.
    rate: usize,
    interlaced: bool,
    weights: [usize; 2],
    dc: usize,
    ac: usize,
    run: usize,
}
const fn kind(
    id: usize,
    w: usize,
    unit: usize,
    interlaced: bool,
    weights: [usize; 2],
    [dc, ac, run]: [usize; 3],
) -> Kind {
    let any = w == 0;
    Kind {
        id,
        w,
        unit: if any { 0 } else { unit },
        rate: if any { unit } else { 0 },
        interlaced,
        weights,
        dc,
        ac,
        run,
    }
}
const KINDS: [Kind; 20] = [
    kind(1235, 1920, 917504, false, [0, 1], [0, 0, 0]),
    kind(1237, 1920, 606208, false, [2, 3], [1, 1, 1]),
    kind(1238, 1920, 917504, false, [4, 5], [1, 2, 2]),
    kind(1241, 1920, 458752, true, [6, 7], [0, 0, 0]),
    kind(1242, 1920, 303104, true, [8, 9], [1, 1, 1]),
    kind(1243, 1920, 458752, true, [10, 11], [1, 2, 2]),
    kind(1244, 1440, 303104, true, [18, 19], [1, 1, 1]),
    kind(1250, 1280, 458752, false, [12, 13], [0, 3, 3]),
    kind(1251, 1280, 458752, false, [14, 15], [1, 4, 3]),
    kind(1252, 1280, 303104, false, [16, 17], [1, 5, 3]),
    kind(1253, 1920, 188416, false, [2, 3], [1, 1, 1]),
    kind(1256, 1920, 1835008, false, [0, 0], [0, 0, 0]),
    kind(1258, 960, 212992, false, [16, 17], [1, 5, 3]),
    kind(1259, 1440, 417792, false, [2, 3], [1, 1, 1]),
    kind(1260, 1440, 417792, true, [18, 19], [1, 1, 1]),
    kind(1270, 0, 57344, false, [0, 0], [0, 0, 0]),
    kind(1271, 0, 28672, false, [6, 7], [0, 0, 0]),
    kind(1272, 0, 28672, false, [4, 5], [1, 2, 2]),
    kind(1273, 0, 18944, false, [2, 3], [1, 1, 1]),
    kind(1274, 0, 5888, false, [2, 3], [1, 1, 1]),
];
/// The header in front of a picture or field.
pub(crate) struct Head {
    kind: &'static Kind,
    pub id: usize,
    pub w: usize,
    pub h: usize,
    pub depth: usize,
    /// All planes have full width.
    pub full: bool,
    /// The components are red, green and blue unless the macroblocks say that
    /// they were converted.
    rgb: bool,
    pub interlaced: bool,
    /// This field has the lower lines.
    lower: bool,
    /// Macroblocks can have their fields apart.
    mixed: bool,
    matrix: usize,
    rows: usize,
    /// Where the compressed data begins.
    body: usize,
    /// Bytes of the whole picture.
    pub size: usize,
}
/// Whether a picture may begin here.
pub(crate) fn begins(b: &[u8]) -> bool {
    let Some(b) = b.get(..6) else {
        return false;
    };
    let start = number(&b[..4]);
    b[5] & 0xf0 == 0
        && match b[4] {
            1 | 2 => start == 0x280,
            3 => (0x280..=0x2170).contains(&start) && start.is_multiple_of(4),
            _ => false,
        }
}
pub(crate) fn header(b: &[u8]) -> Option<Head> {
    let b = b.get(..0x170).filter(|b| begins(b))?;
    let word = |i: usize| number(&b[i..i + 2]) as usize;
    let id = number(&b[0x28..0x2c]) as usize;
    let kind = KINDS.iter().find(|k| k.id == id)?;
    let depth = match b[0x21] >> 5 {
        1 => 8,
        2 => 10,
        3 => 12,
        _ => return None,
    };
    let (mut h, mut w) = (word(0x18), word(0x1a));
    let interlaced = b[5] & 2 != 0;
    let rows = word(0x16c);
    if interlaced && h.div_ceil(16) == rows {
        h *= 2
    }
    if kind.w > 0 {
        // The header may tell the size before the picture was made narrower.
        w = kind.w
    }
    let full = b[0x2c] & 64 != 0;
    if full && depth == 8 || w == 0 || rows == 0 || rows << usize::from(interlaced) > h.div_ceil(16)
    {
        return None;
    }
    let body = if rows > 68 { 0x170 + rows * 4 } else { 0x280 };
    let size = if kind.w > 0 {
        kind.unit * if kind.interlaced { 2 } else { 1 }
    } else {
        let blocks = h.div_ceil(16) * w.div_ceil(16);
        let size = blocks * kind.rate / 255;
        ((size + 2048) / 4096 * 4096).max(8192)
    };
    Some(Head {
        kind,
        id,
        w,
        h,
        depth,
        full,
        rgb: full && b[0x2c] & 1 != 0,
        interlaced,
        lower: b[5] & 1 != 0,
        mixed: b[6] & 32 != 0,
        matrix: match b[0x2c] >> 1 & 3 {
            0 => 1,
            1 => 9,
            2 => 10,
            _ => 2,
        },
        rows,
        body,
        size,
    })
}
/// Name of a compression identifier as in the menus of editors.
pub(crate) fn name(id: usize) -> &'static str {
    match id {
        1270 => "DNxHR 444",
        1271 => "DNxHR HQX",
        1272 => "DNxHR HQ",
        1273 => "DNxHR SQ",
        1274 => "DNxHR LB",
        1235 | 1241 | 1250 => "DNxHD 220x",
        1238 | 1243 | 1251 => "DNxHD 220",
        1237 | 1242 | 1252 => "DNxHD 145",
        1253 => "DNxHD 36",
        1256 => "DNxHD 444",
        _ => "DNxHD 100",
    }
}
/// Precision of the coefficients: bits which extend a level, rounding and
/// shift of the scaled level, and extra bits of the first coefficient.
#[derive(Clone, Copy)]
struct Precision {
    more: u32,
    round: i32,
    shift: u32,
    first: u32,
}
/// A picture or one field of it.
struct Unit<'a> {
    head: Head,
    /// Places of the rows and all data.
    starts: Vec<usize>,
    data: &'a [u8],
    precision: Precision,
}
struct Work {
    band: Band,
    scales: [[i32; 64]; 2],
    scale: usize,
}
impl<'a> Unit<'a> {
    fn new(b: &'a [u8]) -> Option<Self> {
        let head = header(b)?;
        let table = b.get(0x170..0x170 + head.rows * 4)?;
        let precision = |more, round, shift, first| Precision {
            more,
            round,
            shift,
            first,
        };
        Some(Self {
            starts: table
                .as_chunks::<4>()
                .0
                .iter()
                .map(|v| number(v) as usize)
                .collect(),
            data: b.get(head.body..)?,
            precision: match (head.depth, head.full) {
                (8, _) => precision(4, 32, 6, 0),
                (10, false) if head.id != 1271 => precision(6, 8, 4, 0),
                (10, _) => precision(6, 32, 6, 0),
                (_, false) => precision(6, 8, 4, 2),
                _ => precision(6, 32, 4, 2),
            },
            head,
        })
    }
    /// Whether the planes hold green, blue and red.
    fn rgb(&self) -> bool {
        let first = self.starts.first().and_then(|&i| self.data.get(i + 1));
        self.head.rgb && first.is_some_and(|v| v & 16 == 0)
    }
    /// Decode one block. Returns whether it has more than one value.
    #[inline(always)]
    fn block(
        &self,
        b: &mut Reader,
        scale: &[i32; 64],
        weights: &[u8; 64],
        last: &mut i32,
        out: &mut dct::Block,
    ) -> Option<bool> {
        let p = self.precision;
        let t = &*TABLES;
        let (ac, run) = (&t.ac[self.head.kind.ac], &t.run[self.head.kind.run]);
        let word = b.window();
        let (n, used) = t.dc[self.head.kind.dc].read(word);
        if n > 16 {
            return None;
        }
        b.pos += used as usize + n as usize;
        if n > 0 {
            // Small values stand for negative ones.
            let v = (word << used >> (64 - n)) as i32;
            let v = if v >> (n - 1) == 0 {
                v + 1 - (1 << n)
            } else {
                v
            };
            *last = last.wrapping_add(v << p.first)
        }
        out[0] = *last as i16;
        let mut i = 0;
        loop {
            let mut word = b.window();
            let (symbol, used) = ac.read(word);
            if symbol == 0 {
                b.pos += used as usize;
                return Some(i > 0);
            }
            if symbol == u16::MAX {
                return None;
            }
            word <<= used;
            let sign = word as i64 >> 63;
            word <<= 1;
            let mut used = used + 1;
            let mut level = (symbol >> 2) as i32;
            if symbol & 1 != 0 {
                level += ((word >> (64 - p.more)) as i32) << 7;
                word <<= p.more;
                used += p.more
            }
            if symbol & 2 != 0 {
                let (r, n) = run.read(word);
                i += r as usize;
                used += n
            }
            b.pos += used as usize;
            i += 1;
            if i > 63 {
                return None;
            }
            let mut v = level * scale[i] + (scale[i] >> 1);
            if p.round < 32 || weights[i] != 32 {
                v += p.round
            }
            let (v, sign) = (v >> p.shift, sign as i32);
            let at = dct::ZIGZAG[i];
            out[(at % 8 * 8 + at / 8) as usize] = ((v ^ sign) - sign) as i16
        }
    }
    /// Decode a row of macroblocks into the band.
    fn row(&self, work: &mut Work, row: usize) -> Option<()> {
        let h = &self.head;
        let mut b = Reader::new(self.data.get(*self.starts.get(row)?..)?);
        let mut last = [1 << (h.depth + 2); 3];
        let weights = h.kind.weights.map(|w| &TABLES.weights[w]);
        let count = if h.full { 12 } else { 8 };
        let columns = h.w.div_ceil(16);
        for x in 0..columns {
            let word = b.window();
            let apart = h.mixed && word >> 63 != 0;
            // All macroblocks use the same colours.
            if h.rgb && (word >> 52 & 1 == 0) != self.rgb() {
                return None;
            }
            let scale = (word << usize::from(h.mixed) >> (53 + usize::from(h.mixed))) as usize;
            b.pos += 12;
            if scale != work.scale {
                work.scale = scale;
                for (s, w) in work.scales.iter_mut().zip(weights) {
                    *s = w.map(|w| w as i32 * scale as i32)
                }
            }
            for n in 0..count {
                // Pairs of luma alternate with colour.
                let (c, column, line) = if h.full {
                    (n / 2 % 3, n % 2, n / 6)
                } else if n & 2 != 0 {
                    (1 + n % 2, 0, n / 4)
                } else {
                    (0, n % 2, n / 4)
                };
                let table = c.min(1);
                let mut block = [0; 64];
                let some = self.block(
                    &mut b,
                    &work.scales[table],
                    weights[table],
                    &mut last[c],
                    &mut block,
                )?;
                let c = if self.rgb() { [2, 0, 1][c] } else { c };
                let stride = work.band.stride(c);
                let left = x * (stride / columns) + column * 8;
                let (top, step) = if apart { (line, 2) } else { (line * 8, 1) };
                let out = &mut work.band.planes[c][top * stride + left..];
                let (step, high) = (step * stride, (1 << h.depth) - 1);
                match (h.depth, some) {
                    (8, true) => dct::store::<{ dct::EIGHT }>(&block, 0, out, step, 0, high),
                    (8, _) => dct::flat::<{ dct::EIGHT }>(block[0], 0, out, step, 0, high),
                    (10, true) => dct::store::<{ dct::TEN }>(&block, 0, out, step, 0, high),
                    (10, _) => dct::flat::<{ dct::TEN }>(block[0], 0, out, step, 0, high),
                    (_, true) => dct::store::<{ dct::TWELVE }>(&block, 0, out, step, 0, high),
                    _ => dct::flat::<{ dct::TWELVE }>(block[0], 0, out, step, 0, high),
                }
            }
            if b.pos > b.data.len() * 8 {
                return None;
            }
        }
        Some(())
    }
}
#[derive(Default)]
pub(crate) struct Decoder {
    out: Vec<u8>,
    shape: Shape,
}
impl Decoder {
    pub fn picture(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        let first = Unit::new(data)?;
        let h = &first.head;
        let shape = Shape {
            w: h.w,
            h: h.h,
            full: h.full,
            bytes: if h.depth == 8 { 1 } else { 2 },
        }
        .valid()?;
        if shape != self.shape {
            self.shape = shape;
            self.out = vec![0; shape.len()]
        }
        let (depth, interlaced, lower) = (h.depth, h.interlaced, h.lower);
        let (full, rgb, matrix) = (h.full, first.rgb(), h.matrix);
        let columns = h.w.div_ceil(16);
        let mut units = vec![first];
        let mut whole = true;
        if interlaced {
            let size = units[0].head.size / 2;
            let second = data.get(size..).and_then(Unit::new).filter(|u| {
                let h = &u.head;
                (h.w, h.h, h.depth, h.full) == (shape.w, shape.h, depth, full)
            });
            whole = second.is_some();
            units.extend(second)
        }
        let state = || Work {
            band: Band::new(columns, full),
            scales: [[0; 64]; 2],
            scale: usize::MAX,
        };
        let bad = AtomicUsize::new(0);
        let work = |work: &mut Work, mut strip: Strip| {
            for (i, unit) in units.iter().enumerate() {
                if strip.row >= unit.head.rows {
                    continue;
                }
                // A damaged row keeps what the last picture shows.
                if unit.row(work, strip.row).is_none() {
                    bad.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let line = usize::from(interlaced && (i == 1) != lower);
                strip.put(&work.band, 0..shape.w, line, 1 + usize::from(interlaced))
            }
        };
        let strips = shape.strips(&mut self.out, if interlaced { 32 } else { 16 });
        each(strips, crew(shape.w * shape.h), state, work);
        let bad = bad.into_inner();
        let all: usize = units.iter().map(|u| u.head.rows).sum();
        if (bad > 0 || !whole) && !m.recovery || bad == all {
            return None;
        }
        m.recovered += u64::from(bad > 0);
        m.first_field = interlaced.then_some(usize::from(lower));
        let mut signal = m.signal;
        let chroma = match (full, rgb) {
            (false, _) => Chroma::C422,
            (_, false) => Chroma::C444,
            _ => Chroma::Rgb,
        };
        if matches!(signal.matrix, 0 | 2) {
            signal.matrix = matrix
        }
        super::show(m, &self.out, depth, chroma, signal, (shape.w, shape.h))
    }
}
#[test]
fn books_are_complete() {
    let t = &*TABLES;
    assert_eq!((t.weights.len(), t.dc.len()), (20, 2));
    assert_eq!((t.ac.len(), t.run.len()), (6, 4));
    for b in t.ac.iter().chain(&t.run).chain(&t.dc) {
        assert!(b.short.iter().any(|s| s.1 > 0));
        let mut seen = std::collections::HashSet::new();
        for word in 0..1u64 << 16 {
            let (s, n) = b.read(word << 48);
            assert_eq!((s, n), {
                let (s, n) = b.long(word << 48);
                (s, n as u32)
            });
            seen.insert(s);
        }
        seen.remove(&u16::MAX);
        assert_eq!(seen.len(), b.symbols.len());
    }
}
