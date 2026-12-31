//! Letters of TrueType and OpenType fonts. Films bring fonts of their own, so
//! a font is as little trusted as a film: every access is checked, and the
//! work for one letter has a limit.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
/// Glyphs inside glyphs, points and drawing commands of one letter.
const PARTS: usize = 64;
const POINTS: usize = 20_000;
const COMMANDS: usize = 100_000;
/// Pixels of a letter in each direction, and letters that are kept.
const SIDE: f32 = 1024.;
const KEPT: usize = 2048;

type Point = [f32; 2];
fn short(b: &[u8], at: usize) -> Option<usize> {
    let v = b.get(at..at.checked_add(2)?)?;
    Some(u16::from_be_bytes(v.try_into().ok()?) as usize)
}
fn signed(b: &[u8], at: usize) -> Option<f32> {
    Some(short(b, at)? as u16 as i16 as f32)
}
fn long(b: &[u8], at: usize) -> Option<usize> {
    let v = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(v.try_into().ok()?) as usize)
}
fn part(b: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    b.get(at..at.checked_add(len)?)
}

/// The place and the size of a drawn letter.
#[derive(Clone, Copy, Debug, Default)]
pub struct Metrics {
    /// Left edge relative to the pen position, in pixels.
    pub xmin: i32,
    /// The lowest row, counted from the baseline upwards.
    pub ymin: i32,
    /// Width of the rasterised glyph in pixels.
    pub width: usize,
    /// Height of the rasterised glyph in pixels.
    pub height: usize,
    /// Horizontal distance in pixels to advance the pen for the next glyph.
    pub advance_width: f32,
}
type Letter = Arc<(Metrics, Vec<u8>)>;
struct Table {
    at: usize,
    len: usize,
}
/// Owned font data with a cache of glyph bitmaps and metrics.
pub struct Font {
    data: Vec<u8>,
    tables: HashMap<[u8; 4], Table>,
    units: f32,
    glyphs: usize,
    /// Where the table from letters to glyphs starts, and its format.
    map: Option<(usize, usize)>,
    symbols: bool,
    name: Option<String>,
    cff: Option<Cff>,
    kept: Mutex<HashMap<(char, u32), Letter>>,
}

mod cmap;
mod composite;

fn directory(data: &[u8]) -> Option<HashMap<[u8; 4], Table>> {
    // A collection starts with the places of its fonts.
    let start = if data.starts_with(b"ttcf") {
        long(data, 12)?
    } else {
        0
    };
    let head = data.get(start..)?;
    if !head.starts_with(&[0, 1, 0, 0]) && !head.starts_with(b"OTTO") && !head.starts_with(b"true")
    {
        return None;
    }
    let mut tables = HashMap::new();
    for i in 0..short(head, 4)? {
        let row = part(head, 12 + 16 * i, 16)?;
        let (at, len) = (long(row, 8)?, long(row, 12)?);
        if part(data, at, len).is_some() {
            tables.insert(row[..4].try_into().ok()?, Table { at, len });
        }
    }
    Some(tables)
}
impl Font {
    /// Parse an owned TrueType or OpenType font, using the first face of a
    /// collection. Returns `None` if required tables are missing or invalid.
    pub fn from_bytes(data: Vec<u8>) -> Option<Self> {
        let tables = directory(&data)?;
        let mut font = Self {
            data,
            tables,
            units: 0.,
            glyphs: 0,
            map: None,
            symbols: false,
            name: None,
            cff: None,
            kept: Mutex::default(),
        };
        let units = short(font.table(b"head")?, 18)?;
        if !(16..=16384).contains(&units) {
            return None;
        }
        font.units = units as f32;
        font.glyphs = short(font.table(b"maxp")?, 4)?;
        font.table(b"hmtx")?;
        font.cff = font.table(b"CFF ").and_then(Cff::read);
        if font.cff.is_none() && font.table(b"glyf").is_none() {
            return None;
        }
        font.find_map();
        font.name = font.find_name(4).or_else(|| font.find_name(1));
        Some(font)
    }
    fn table(&self, name: &[u8; 4]) -> Option<&[u8]> {
        let t = self.tables.get(name)?;
        part(&self.data, t.at, t.len)
    }
    /// Borrow the font name when a supported name record was found.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }
    fn find_name(&self, id: usize) -> Option<String> {
        let b = self.table(b"name")?;
        let texts = b.get(short(b, 4)?..)?;
        (0..short(b, 2)?.min(4096)).find_map(|i| {
            let row = part(b, 6 + 12 * i, 12)?;
            let platform = short(row, 0)?;
            if short(row, 6)? != id || platform != 0 && platform != 3 {
                return None;
            }
            let raw = part(texts, short(row, 10)?, short(row, 8)?.min(512))?;
            let words: Vec<u16> = raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|v| u16::from_be_bytes([v[0], v[1]]))
                .collect();
            String::from_utf16(&words).ok()
        })
    }
    /// Return whether the character maps to a non-missing glyph.
    /// This lookup does not rasterize or modify the glyph cache.
    pub fn has_glyph(&self, ch: char) -> bool {
        self.glyph(ch) != 0
    }
    fn advance(&self, glyph: usize) -> Option<f32> {
        let count = short(self.table(b"hhea")?, 34)?;
        let last = count.checked_sub(1)?;
        Some(short(self.table(b"hmtx")?, 4 * glyph.min(last))? as f32)
    }
    /// Measure a character at a pixel size clamped to 1 through 256, using the
    /// same cached glyph as [`Self::letter`].
    pub fn metrics(&self, ch: char, size: f32) -> Metrics {
        self.letter(ch, size).0
    }
    /// How much of each pixel a letter covers, from its upper left corner on.
    pub fn letter(&self, ch: char, size: f32) -> Letter {
        let size = if size.is_finite() {
            size.clamp(1., 256.)
        } else {
            1.
        };
        let key = (ch, size.to_bits());
        if let Some(found) = self.kept.lock().ok().and_then(|k| k.get(&key).cloned()) {
            return found;
        }
        let scale = size / self.units;
        let glyph = self.glyph(ch);
        let mut pen = Pen::new(scale);
        let whole = match &self.cff {
            Some(cff) => cff.draw(self.table(b"CFF ").unwrap_or_default(), glyph, &mut pen),
            None => composite::draw(self, glyph, &mut pen),
        };
        pen.close();
        // Nothing is better than half a letter.
        let (mut m, mask) = whole.and_then(|_| pen.fill()).unwrap_or_default();
        m.advance_width = self.advance(glyph).unwrap_or(0.) * scale;
        let made = Arc::new((m, mask));
        if let Ok(mut kept) = self.kept.lock() {
            if kept.len() >= KEPT {
                kept.clear()
            }
            kept.insert(key, made.clone());
        }
        made
    }
}
mod coverage;
use coverage::cover;
mod outlines;
use outlines::{Pen, simple};

/// Where the parts of a Compact Font Format table are.
struct Cff {
    letters: usize,
    globals: usize,
    /// The local subroutines, or those of each part of the font.
    locals: Vec<Option<usize>>,
    select: Option<usize>,
}
/// An entry of a list, and how many there are.
fn entry(b: &[u8], at: usize, i: usize) -> Option<&[u8]> {
    let count = short(b, at)?;
    let size = *b.get(at + 2)? as usize;
    if i >= count || !(1..=4).contains(&size) {
        return None;
    }
    let offset = |k: usize| {
        let v = part(b, at + 3 + k * size, size)?;
        Some(v.iter().fold(0usize, |v, &x| v << 8 | x as usize))
    };
    let base = at + 2 + (count + 1) * size;
    b.get(base.checked_add(offset(i)?)?..base.checked_add(offset(i + 1)?)?)
}
/// Where a list ends.
fn after(b: &[u8], at: usize) -> Option<usize> {
    let count = short(b, at)?;
    if count == 0 {
        return Some(at + 2);
    }
    let last = entry(b, at, count - 1)?;
    Some(last.as_ptr_range().end as usize - b.as_ptr() as usize)
}

// Real numbers are encoded as nibbles up to the terminator.
// Dictionary offsets never use them.
fn skip_real(b: &[u8], mut i: usize) -> usize {
    while b.get(i).is_some_and(|v| v & 15 != 15) {
        i += 1
    }
    i + 1
}

fn operand(b: &[u8], v: usize, at: &mut usize) -> usize {
    let mut i = *at;
    let value = match v {
        28 => {
            i += 2;
            short(b, i - 2).unwrap_or(0)
        }
        29 => {
            i += 4;
            long(b, i - 4).unwrap_or(0)
        }
        30 => {
            i = skip_real(b, i);
            0
        }
        32..=246 => v.saturating_sub(139),
        247..=250 => {
            let low = b.get(i).map_or(0, |&v| v as usize);
            i += 1;
            (v - 247) * 256 + low + 108
        }
        251..=254 => {
            i += 1;
            0
        }
        _ => 0,
    };
    *at = i;
    value
}
/// The numbers that stand before a key of a dictionary.
fn dictionary(b: &[u8]) -> HashMap<usize, Vec<usize>> {
    let (mut out, mut values, mut at) = (HashMap::new(), vec![], 0);
    while let Some(&v) = b.get(at) {
        at += 1;
        let v = v as usize;
        if v <= 21 {
            let key = if v == 12 {
                at += 1;
                1200 + b.get(at - 1).map_or(0, |&v| v as usize)
            } else {
                v
            };
            out.insert(key, std::mem::take(&mut values));
            continue;
        }
        let number = operand(b, v, &mut at);
        if values.len() < 48 {
            values.push(number)
        }
    }
    out
}
impl Cff {
    fn read(b: &[u8]) -> Option<Self> {
        let names = *b.get(2)? as usize;
        let tops = after(b, names)?;
        let top = dictionary(entry(b, tops, 0)?);
        let globals = after(b, after(b, tops)?)?;
        let one = |d: &HashMap<usize, Vec<usize>>, k| d.get(&k)?.first().copied();
        let local = |d: &HashMap<usize, Vec<usize>>| {
            let &[len, at] = d.get(&18)?.as_slice() else {
                return None;
            };
            at.checked_add(one(&dictionary(part(b, at, len)?), 19)?)
        };
        let (locals, select) = if let Some(list) = one(&top, 1236) {
            let count = short(b, list)?.min(256);
            let all = (0..count).map(|i| local(&dictionary(entry(b, list, i)?)));
            (all.collect(), one(&top, 1237))
        } else {
            (vec![local(&top)], None)
        };
        Some(Self {
            letters: one(&top, 17)?,
            globals,
            locals,
            select,
        })
    }
    /// Which part of the font a glyph belongs to.
    fn part(&self, b: &[u8], glyph: usize) -> Option<usize> {
        let Some(at) = self.select else {
            return Some(0);
        };
        if *b.get(at)? == 0 {
            return Some(*b.get(at + 1 + glyph)? as usize);
        }
        let count = short(b, at + 1)?;
        (0..count).rev().find_map(|i| {
            let row = at + 3 + 3 * i;
            (short(b, row)? <= glyph).then(|| b.get(row + 2).map(|&v| v as usize))?
        })
    }
    fn draw(&self, b: &[u8], glyph: usize, pen: &mut Pen) -> Option<()> {
        let local = self.locals.get(self.part(b, glyph)?).copied().flatten();
        let mut run = Run {
            b,
            lists: [local, Some(self.globals)],
            stack: vec![],
            stems: 0,
            at: [0.; 2],
            commands: 0,
        };
        run.run(entry(b, self.letters, glyph)?, 0, pen)?;
        Some(())
    }
}
mod charstrings;
use charstrings::Run;

#[cfg(test)]
mod tests;
