//! Select Unicode mappings and resolve glyph indices without rasterizing.
use super::data::{Directory, long, short};

fn segment(count: usize, c: usize, end: impl Fn(usize) -> Option<usize>) -> Option<usize> {
    // The stretches are sorted by their ends.
    let (mut low, mut high) = (0, count);
    while low < high {
        let mid = (low + high) / 2;
        if end(mid)? < c {
            low = mid + 1
        } else {
            high = mid
        }
    }
    Some(low)
}

fn format_four(b: &[u8], c: usize) -> Option<usize> {
    let c = u16::try_from(c).ok()? as usize;
    let count = short(b, 6)? / 2;
    let (ends, starts) = (14, 16 + 2 * count);
    let low = segment(count, c, |mid| short(b, ends + 2 * mid))?;
    let start = short(b, starts + 2 * low).filter(|&s| low < count && s <= c)?;
    let delta = short(b, starts + 2 * count + 2 * low)?;
    let place = starts + 4 * count + 2 * low;
    let offset = short(b, place)?;
    let g = if offset == 0 {
        c
    } else {
        match short(b, place + offset + 2 * (c - start))? {
            0 => return None,
            g => g,
        }
    };
    Some((g + delta) & 0xffff)
}

fn format_twelve(b: &[u8], c: usize) -> Option<usize> {
    let count = long(b, 12)?.min(b.len() / 12);
    let low = segment(count, c, |mid| long(b, 20 + 12 * mid))?;
    let start = long(b, 16 + 12 * low).filter(|&s| s <= c)?;
    if long(b, 20 + 12 * low)? < c {
        return None;
    }
    long(b, 24 + 12 * low)?.checked_add(c - start)
}

pub(super) struct Mapping {
    at: usize,
    format: usize,
    symbols: bool,
    glyphs: usize,
}
fn preference(platform: usize, kind: usize, format: usize) -> usize {
    match (platform, kind, format) {
        (3, 10, 12) | (0, _, 12) => 5,
        (3, 1, 4) => 4,
        (0, _, 4) => 3,
        (3, 0, 4) => 2,
        (_, _, 0 | 6) => 1,
        _ => 0,
    }
}
impl Mapping {
    pub(super) fn new(data: &Directory, glyphs: usize) -> Option<Self> {
        let b = data.table(b"cmap")?;
        let mut best = (0, None, false);
        for i in 0..short(b, 2).unwrap_or(0).min(256) {
            let row = 4 + 8 * i;
            let (Some(platform), Some(kind), Some(at)) =
                (short(b, row), short(b, row + 2), long(b, row + 4))
            else {
                break;
            };
            let Some(format) = short(b, at) else { continue };
            let score = preference(platform, kind, format);
            if score > best.0 {
                best = (score, Some((at, format)), (platform, kind) == (3, 0))
            }
        }
        let (at, format) = best.1?;
        Some(Self {
            at,
            format,
            symbols: best.2,
            glyphs,
        })
    }

    fn lookup(&self, data: &Directory, c: usize) -> Option<usize> {
        let b = data.table(b"cmap")?.get(self.at..)?;
        let found = match self.format {
            0 => *b.get(6 + c).filter(|_| c < 256)? as usize,
            6 => short(
                b,
                10 + 2 * c
                    .checked_sub(short(b, 6)?)
                    .filter(|&i| Some(i) < short(b, 8))?,
            )?,
            4 => format_four(b, c)?,
            _ => format_twelve(b, c)?,
        };
        (found < self.glyphs).then_some(found)
    }
    /// The glyph of a letter, or 0 if the font has none.
    pub(super) fn glyph(&self, data: &Directory, ch: char) -> usize {
        let c = ch as usize;
        let symbol = || {
            self.symbols
                .then(|| self.lookup(data, 0xf000 + c))
                .flatten()
        };
        self.lookup(data, c).or_else(symbol).unwrap_or(0)
    }
}

#[test]
fn cmap_ranges_include_both_edges_and_skip_gaps() {
    let bytes: Vec<_> = [12u32 << 16, 40, 0, 2, 65, 67, 10, 0x10001, 0x10003, 50]
        .into_iter()
        .flat_map(u32::to_be_bytes)
        .collect();
    assert_eq!(format_twelve(&bytes, 65), Some(10));
    assert_eq!(format_twelve(&bytes, 67), Some(12));
    assert_eq!(format_twelve(&bytes, 68), None);
    assert_eq!(format_twelve(&bytes, 0x10001), Some(50));
    assert_eq!(format_twelve(&bytes, 0x10003), Some(52));
    assert_eq!(format_twelve(&bytes[..39], 0x10003), None);
    assert_eq!(format_twelve(&bytes, 0x10004), None);
}
