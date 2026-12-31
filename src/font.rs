//! Letters of TrueType and OpenType fonts. Films bring fonts of their own, so
//! a font is as little trusted as a film: every access is checked, and the
//! work for one letter has a limit.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

mod data;
use data::{Directory, entry, long, part, short};
mod cmap;
use cmap::Mapping;
mod composite;
mod coverage;
mod outlines;
pub use outlines::Metrics;
use outlines::Pen;
mod charstrings;
use charstrings::Run;

const KEPT: usize = 2048;

type Letter = Arc<(Metrics, Vec<u8>)>;
/// Owned font data with a cache of glyph bitmaps and metrics.
pub struct Font {
    data: Directory,
    units: f32,
    mapping: Option<Mapping>,
    name: Option<String>,
    cff: Option<Cff>,
    kept: Mutex<HashMap<(char, u32), Letter>>,
}

impl Font {
    /// Parse an owned TrueType or OpenType font, using the first face of a
    /// collection. Returns `None` if required tables are missing or invalid.
    pub fn from_bytes(data: Vec<u8>) -> Option<Self> {
        let data = Directory::new(data)?;
        let units = short(data.table(b"head")?, 18)?;
        if !(16..=16384).contains(&units) {
            return None;
        }
        let glyphs = short(data.table(b"maxp")?, 4)?;
        data.table(b"hmtx")?;
        let cff = data.table(b"CFF ").and_then(Cff::read);
        if cff.is_none() && data.table(b"glyf").is_none() {
            return None;
        }
        let mut font = Self {
            mapping: Mapping::new(&data, glyphs),
            data,
            units: units as f32,
            name: None,
            cff,
            kept: Mutex::default(),
        };
        font.name = font.find_name(4).or_else(|| font.find_name(1));
        Some(font)
    }
    fn glyph(&self, ch: char) -> usize {
        self.mapping
            .as_ref()
            .map_or(0, |map| map.glyph(&self.data, ch))
    }
    /// Borrow the font name when a supported name record was found.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }
    fn find_name(&self, id: usize) -> Option<String> {
        let b = self.data.table(b"name")?;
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
        let count = short(self.data.table(b"hhea")?, 34)?;
        let last = count.checked_sub(1)?;
        Some(short(self.data.table(b"hmtx")?, 4 * glyph.min(last))? as f32)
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
        let made = self.rasterize(ch, size);
        if let Ok(mut kept) = self.kept.lock() {
            if kept.len() >= KEPT {
                kept.clear()
            }
            kept.insert(key, made.clone());
        }
        made
    }

    fn rasterize(&self, ch: char, size: f32) -> Letter {
        let scale = size / self.units;
        let glyph = self.glyph(ch);
        let mut pen = Pen::new(scale);
        let whole = match &self.cff {
            Some(cff) => cff.draw(
                self.data.table(b"CFF ").unwrap_or_default(),
                glyph,
                &mut pen,
            ),
            None => composite::draw(&self.data, glyph, &mut pen),
        };
        pen.close();
        // Nothing is better than half a letter.
        let (mut m, mask) = whole.and_then(|_| pen.fill()).unwrap_or_default();
        m.advance_width = self.advance(glyph).unwrap_or(0.) * scale;
        Arc::new((m, mask))
    }
}

/// Where the parts of a Compact Font Format table are.
struct Cff {
    letters: usize,
    globals: usize,
    /// The local subroutines, or those of each part of the font.
    locals: Vec<Option<usize>>,
    select: Option<usize>,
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

#[cfg(test)]
mod tests;
