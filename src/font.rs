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
    pub xmin: i32,
    /// The lowest row, counted from the baseline upwards.
    pub ymin: i32,
    pub width: usize,
    pub height: usize,
    pub advance_width: f32,
}
type Letter = Arc<(Metrics, Vec<u8>)>;
struct Table {
    at: usize,
    len: usize,
}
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
impl Font {
    pub fn from_bytes(data: Vec<u8>) -> Option<Self> {
        // A collection starts with the places of its fonts.
        let start = if data.starts_with(b"ttcf") {
            long(&data, 12)?
        } else {
            0
        };
        let head = data.get(start..)?;
        if !head.starts_with(&[0, 1, 0, 0])
            && !head.starts_with(b"OTTO")
            && !head.starts_with(b"true")
        {
            return None;
        }
        let mut tables = HashMap::new();
        for i in 0..short(head, 4)? {
            let row = part(head, 12 + 16 * i, 16)?;
            let (at, len) = (long(row, 8)?, long(row, 12)?);
            if part(&data, at, len).is_some() {
                tables.insert(row[..4].try_into().ok()?, Table { at, len });
            }
        }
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
                .chunks_exact(2)
                .map(|v| u16::from_be_bytes([v[0], v[1]]))
                .collect();
            String::from_utf16(&words).ok()
        })
    }
    fn find_map(&mut self) {
        let Some(b) = self.table(b"cmap") else {
            return;
        };
        let mut best = (0, None, false);
        for i in 0..short(b, 2).unwrap_or(0).min(256) {
            let row = 4 + 8 * i;
            let (Some(platform), Some(kind), Some(at)) =
                (short(b, row), short(b, row + 2), long(b, row + 4))
            else {
                break;
            };
            let Some(format) = short(b, at) else { continue };
            let score = match (platform, kind, format) {
                (3, 10, 12) | (0, _, 12) => 5,
                (3, 1, 4) => 4,
                (0, _, 4) => 3,
                (3, 0, 4) => 2,
                (_, _, 0 | 6) => 1,
                _ => 0,
            };
            if score > best.0 {
                best = (score, Some((at, format)), (platform, kind) == (3, 0))
            }
        }
        (self.map, self.symbols) = (best.1, best.2)
    }
    /// Return whether the character maps to a non-missing glyph.
    /// This lookup does not rasterize or modify the glyph cache.
    pub fn has_glyph(&self, ch: char) -> bool {
        self.glyph(ch) != 0
    }
    /// The glyph of a letter, or 0 if the font has none.
    fn glyph(&self, ch: char) -> usize {
        let find = |c: usize| {
            let (at, format) = self.map?;
            let b = self.table(b"cmap")?.get(at..)?;
            let found = match format {
                0 => *b.get(6 + c).filter(|_| c < 256)? as usize,
                6 => short(
                    b,
                    10 + 2 * c
                        .checked_sub(short(b, 6)?)
                        .filter(|&i| Some(i) < short(b, 8))?,
                )?,
                4 => {
                    let c = u16::try_from(c).ok()? as usize;
                    let count = short(b, 6)? / 2;
                    let (ends, starts) = (14, 16 + 2 * count);
                    // The stretches are sorted by their ends.
                    let (mut low, mut high) = (0, count);
                    while low < high {
                        let mid = (low + high) / 2;
                        if short(b, ends + 2 * mid)? < c {
                            low = mid + 1
                        } else {
                            high = mid
                        }
                    }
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
                    (g + delta) & 0xffff
                }
                _ => {
                    let (mut low, mut high) = (0, long(b, 12)?.min(b.len() / 12));
                    while low < high {
                        let mid = (low + high) / 2;
                        if long(b, 20 + 12 * mid)? < c {
                            low = mid + 1
                        } else {
                            high = mid
                        }
                    }
                    let start = long(b, 16 + 12 * low).filter(|&s| s <= c)?;
                    if long(b, 20 + 12 * low)? < c {
                        return None;
                    }
                    long(b, 24 + 12 * low)?.checked_add(c - start)?
                }
            };
            (found < self.glyphs).then_some(found)
        };
        let c = ch as usize;
        let symbol = || self.symbols.then(|| find(0xf000 + c)).flatten();
        find(c).or_else(symbol).unwrap_or(0)
    }
    fn advance(&self, glyph: usize) -> Option<f32> {
        let count = short(self.table(b"hhea")?, 34)?;
        let last = count.checked_sub(1)?;
        Some(short(self.table(b"hmtx")?, 4 * glyph.min(last))? as f32)
    }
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
            None => self.outline(glyph, [1., 0., 0., 1., 0., 0.], 0, &mut 0, &mut pen),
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
    /// Draws a TrueType glyph and those that it is made of.
    fn outline(
        &self,
        glyph: usize,
        m: [f32; 6],
        depth: usize,
        parts: &mut usize,
        pen: &mut Pen,
    ) -> Option<()> {
        *parts += 1;
        if *parts > PARTS || depth > 8 {
            return None;
        }
        let loca = self.table(b"loca")?;
        let (from, to) = if short(self.table(b"head")?, 50)? == 0 {
            (2 * short(loca, 2 * glyph)?, 2 * short(loca, 2 * glyph + 2)?)
        } else {
            (long(loca, 4 * glyph)?, long(loca, 4 * glyph + 4)?)
        };
        if from == to {
            return Some(());
        }
        let b = self.table(b"glyf")?.get(from..to)?;
        let place = |[x, y]: Point| [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
        let contours = signed(b, 0)?;
        if contours >= 0. {
            return simple(b, contours as usize, place, pen);
        }
        let mut at = 10;
        loop {
            let (flags, child) = (short(b, at)?, short(b, at + 2)?);
            at += 4;
            let offset = if flags & 1 != 0 {
                at += 4;
                [signed(b, at - 4)?, signed(b, at - 2)?]
            } else {
                at += 2;
                [*b.get(at - 2)? as i8 as f32, *b.get(at - 1)? as i8 as f32]
            };
            // Otherwise the numbers of two points that shall meet.
            let [x, y] = if flags & 2 != 0 { offset } else { [0.; 2] };
            let mut fraction = || {
                at += 2;
                Some(signed(b, at - 2)? / 16384.)
            };
            let [p, q, r, s] = if flags & 8 != 0 {
                let v = fraction()?;
                [v, 0., 0., v]
            } else if flags & 0x40 != 0 {
                [fraction()?, 0., 0., fraction()?]
            } else if flags & 0x80 != 0 {
                [fraction()?, fraction()?, fraction()?, fraction()?]
            } else {
                [1., 0., 0., 1.]
            };
            let [e, f] = place([x, y]);
            let inner = [
                m[0] * p + m[2] * q,
                m[1] * p + m[3] * q,
                m[0] * r + m[2] * s,
                m[1] * r + m[3] * s,
                e,
                f,
            ];
            self.outline(child, inner, depth + 1, parts, pen)?;
            if flags & 0x20 == 0 {
                return Some(());
            }
        }
    }
}
/// Draws a TrueType glyph that has points of its own.
fn simple(b: &[u8], contours: usize, place: impl Fn(Point) -> Point, pen: &mut Pen) -> Option<()> {
    if contours == 0 {
        return Some(());
    }
    let count = short(b, 10 + 2 * (contours - 1))? + 1;
    if count > POINTS {
        return None;
    }
    let mut at = 10 + 2 * contours;
    at += 2 + short(b, at)?;
    let mut flags = Vec::with_capacity(count);
    while flags.len() < count {
        let f = *b.get(at)?;
        at += 1;
        flags.push(f);
        if f & 8 != 0 {
            let more = *b.get(at)? as usize;
            at += 1;
            flags.resize((flags.len() + more).min(count), f)
        }
    }
    let mut points = vec![[0.; 2]; count];
    for (axis, (small, same)) in [(2, 16), (4, 32)].into_iter().enumerate() {
        let mut v = 0.;
        for (p, f) in points.iter_mut().zip(&flags) {
            if f & small != 0 {
                let d = *b.get(at)? as f32;
                at += 1;
                v += if f & same != 0 { d } else { -d }
            } else if f & same == 0 {
                v += signed(b, at)?;
                at += 2
            }
            p[axis] = v
        }
    }
    let mut first = 0;
    for i in 0..contours {
        let end = short(b, 10 + 2 * i)? + 1;
        let ring = points.get(first..end)?;
        let on = |k: usize| flags[first + k % ring.len()] & 1 != 0;
        let point = |k: usize| place(ring[k % ring.len()]);
        let between = |a: Point, b: Point| [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
        if ring.len() > 1 {
            // Begin at a point of the line, or between two that bend it.
            let begin = (0..ring.len()).find(|&k| on(k));
            let start = begin.map_or_else(|| between(point(0), point(1)), point);
            let begin = begin.unwrap_or(0);
            pen.start(start)?;
            let mut bend = None;
            for k in begin + 1..=begin + ring.len() {
                let p = point(k);
                match (on(k), bend.take()) {
                    (true, None) => pen.line(p)?,
                    (true, Some(c)) => pen.quad(c, p)?,
                    (false, None) => bend = Some(p),
                    (false, Some(c)) => {
                        pen.quad(c, between(c, p))?;
                        bend = Some(p)
                    }
                }
            }
            if let Some(c) = bend {
                pen.quad(c, start)?
            }
            pen.close()
        }
        first = end
    }
    Some(())
}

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
/// The numbers that stand before a key of a dictionary.
fn dictionary(b: &[u8]) -> HashMap<usize, Vec<usize>> {
    let (mut out, mut values, mut at) = (HashMap::new(), vec![], 0);
    while let Some(&v) = b.get(at) {
        at += 1;
        let v = v as usize;
        let next = |k: usize| b.get(at + k).map_or(0, |&v| v as usize);
        let number = match v {
            0..=21 => {
                let key = if v == 12 {
                    at += 1;
                    1200 + b.get(at - 1).map_or(0, |&v| v as usize)
                } else {
                    v
                };
                out.insert(key, std::mem::take(&mut values));
                continue;
            }
            28 => {
                at += 2;
                short(b, at - 2).unwrap_or(0)
            }
            29 => {
                at += 4;
                long(b, at - 4).unwrap_or(0)
            }
            30 => {
                // A decimal number. No place is one.
                while b.get(at).is_some_and(|v| v & 15 != 15) {
                    at += 1
                }
                at += 1;
                0
            }
            32..=246 => v.saturating_sub(139),
            247..=250 => {
                let low = next(0);
                at += 1;
                (v - 247) * 256 + low + 108
            }
            251..=254 => {
                at += 1;
                0
            }
            _ => 0,
        };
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
/// Runs the drawing commands of a glyph.
struct Run<'a> {
    b: &'a [u8],
    /// The local and the global subroutines.
    lists: [Option<usize>; 2],
    stack: Vec<f32>,
    stems: usize,
    at: Point,
    commands: usize,
}
impl Run<'_> {
    fn line(&mut self, x: f32, y: f32, pen: &mut Pen) -> Option<()> {
        self.at = [self.at[0] + x, self.at[1] + y];
        pen.line(self.at)
    }
    fn curve(&mut self, d: [f32; 6], pen: &mut Pen) -> Option<()> {
        let a = [self.at[0] + d[0], self.at[1] + d[1]];
        let b = [a[0] + d[2], a[1] + d[3]];
        self.at = [b[0] + d[4], b[1] + d[5]];
        pen.cubic(a, b, self.at)
    }
    fn start(&mut self, x: f32, y: f32, pen: &mut Pen) -> Option<()> {
        pen.close();
        self.at = [self.at[0] + x, self.at[1] + y];
        self.stack.clear();
        pen.start(self.at)
    }
    /// Says whether the glyph has ended.
    fn run(&mut self, code: &[u8], depth: usize, pen: &mut Pen) -> Option<bool> {
        let mut i = 0;
        while let Some(&op) = code.get(i) {
            i += 1;
            self.commands += 1;
            if self.commands > COMMANDS {
                return None;
            }
            let number = match op {
                28 => {
                    i += 2;
                    Some(signed(code, i - 2)?)
                }
                32..=246 => Some(op as f32 - 139.),
                247..=250 => {
                    i += 1;
                    Some((op as f32 - 247.) * 256. + *code.get(i - 1)? as f32 + 108.)
                }
                251..=254 => {
                    i += 1;
                    Some((251. - op as f32) * 256. - *code.get(i - 1)? as f32 - 108.)
                }
                255 => {
                    i += 4;
                    Some(long(code, i - 4)? as u32 as i32 as f32 / 65536.)
                }
                _ => None,
            };
            if let Some(v) = number {
                if self.stack.len() >= 513 {
                    return None;
                }
                self.stack.push(v);
                continue;
            }
            if let 10 | 29 = op {
                let list = self.lists[(op == 29) as usize]?;
                let bias = match short(self.b, list)? {
                    0..1240 => 107.,
                    1240..33900 => 1131.,
                    _ => 32768.,
                };
                let n = self.stack.pop()? + bias;
                if n < 0. || depth >= 10 {
                    return None;
                }
                if self.run(entry(self.b, list, n as usize)?, depth + 1, pen)? {
                    return Some(true);
                }
                continue;
            }
            let s = std::mem::take(&mut self.stack);
            let n = s.len();
            match op {
                11 => {
                    self.stack = s;
                    return Some(false);
                }
                14 => return Some(true),
                1 | 3 | 18 | 23 => self.stems += n / 2,
                19 | 20 => {
                    self.stems += n / 2;
                    i += self.stems.div_ceil(8)
                }
                // The width of the glyph may stand before the first numbers.
                21 => self.start(*s.get(n.checked_sub(2)?)?, s[n - 1], pen)?,
                22 => self.start(*s.last()?, 0., pen)?,
                4 => self.start(0., *s.last()?, pen)?,
                5 => {
                    for v in s.chunks_exact(2) {
                        self.line(v[0], v[1], pen)?
                    }
                }
                6 | 7 => {
                    for (k, &v) in s.iter().enumerate() {
                        if (k % 2 == 0) == (op == 6) {
                            self.line(v, 0., pen)?
                        } else {
                            self.line(0., v, pen)?
                        }
                    }
                }
                8 | 24 => {
                    for v in s.chunks_exact(6) {
                        self.curve(v.try_into().ok()?, pen)?
                    }
                    if op == 24 && n % 6 == 2 {
                        self.line(s[n - 2], s[n - 1], pen)?
                    }
                }
                25 => {
                    let (lines, last) = s.split_at(n.checked_sub(6)?);
                    for v in lines.chunks_exact(2) {
                        self.line(v[0], v[1], pen)?
                    }
                    self.curve(last.try_into().ok()?, pen)?
                }
                26 | 27 => {
                    let (mut side, rest) = match n % 4 {
                        1 => (s[0], &s[1..]),
                        _ => (0., &s[..]),
                    };
                    for v in rest.chunks_exact(4) {
                        let side = std::mem::take(&mut side);
                        self.curve(
                            if op == 26 {
                                [side, v[0], v[1], v[2], 0., v[3]]
                            } else {
                                [v[0], side, v[1], v[2], v[3], 0.]
                            },
                            pen,
                        )?
                    }
                }
                30 | 31 => {
                    let mut across = op == 31;
                    let count = n / 4;
                    for (k, v) in s.chunks_exact(4).enumerate() {
                        let last = if k + 1 == count && n % 4 == 1 {
                            s[n - 1]
                        } else {
                            0.
                        };
                        self.curve(
                            if across {
                                [v[0], 0., v[1], v[2], last, v[3]]
                            } else {
                                [0., v[0], v[1], v[2], v[3], last]
                            },
                            pen,
                        )?;
                        across = !across
                    }
                }
                12 => {
                    i += 1;
                    let v = |k: usize| s.get(k).copied().unwrap_or(0.);
                    let (a, b) = match code.get(i - 1)? {
                        34 => (
                            [v(0), 0., v(1), v(2), v(3), 0.],
                            [v(4), 0., v(5), -v(2), v(6), 0.],
                        ),
                        35 => (
                            [v(0), v(1), v(2), v(3), v(4), v(5)],
                            [v(6), v(7), v(8), v(9), v(10), v(11)],
                        ),
                        36 => (
                            [v(0), v(1), v(2), v(3), v(4), 0.],
                            [v(5), 0., v(6), v(7), v(8), -(v(1) + v(3) + v(7))],
                        ),
                        37 => {
                            let x = v(0) + v(2) + v(4) + v(6) + v(8);
                            let y = v(1) + v(3) + v(5) + v(7) + v(9);
                            let [ex, ey] = if x.abs() > y.abs() {
                                [v(10), -y]
                            } else {
                                [-x, v(10)]
                            };
                            (
                                [v(0), v(1), v(2), v(3), v(4), v(5)],
                                [v(6), v(7), v(8), v(9), ex, ey],
                            )
                        }
                        // Arithmetic, which fonts do not use.
                        _ => return None,
                    };
                    self.curve(a, pen)?;
                    self.curve(b, pen)?
                }
                _ => (),
            }
        }
        Some(false)
    }
}

/// Collects the lines of a letter in pixels.
struct Pen {
    scale: f32,
    lines: Vec<[Point; 2]>,
    first: Point,
    last: Point,
}
impl Pen {
    fn new(scale: f32) -> Self {
        Self {
            scale,
            lines: vec![],
            first: [0.; 2],
            last: [0.; 2],
        }
    }
    fn scaled(&self, p: Point) -> Point {
        p.map(|v| v * self.scale)
    }
    fn push(&mut self, p: Point) -> Option<()> {
        if self.lines.len() >= POINTS || !p[0].is_finite() || !p[1].is_finite() {
            return None;
        }
        self.lines.push([self.last, p]);
        self.last = p;
        Some(())
    }
    fn start(&mut self, p: Point) -> Option<()> {
        let p = self.scaled(p);
        (self.first, self.last) = (p, p);
        (p[0].is_finite() && p[1].is_finite()).then_some(())
    }
    fn close(&mut self) {
        if self.last != self.first {
            let _ = self.push(self.first);
        }
    }
    fn line(&mut self, p: Point) -> Option<()> {
        self.push(self.scaled(p))
    }
    fn quad(&mut self, c: Point, p: Point) -> Option<()> {
        // The same curve with two points that bend it.
        let [a, c, p] = [self.last, self.scaled(c), self.scaled(p)];
        let near = |v: Point| [0, 1].map(|i| v[i] + (c[i] - v[i]) * 2. / 3.);
        self.bend([a, near(a), near(p), p])
    }
    fn cubic(&mut self, a: Point, b: Point, p: Point) -> Option<()> {
        self.bend([self.last, self.scaled(a), self.scaled(b), self.scaled(p)])
    }
    fn bend(&mut self, [a, b, c, d]: [Point; 4]) -> Option<()> {
        // Lines that stay within a thirtieth of a pixel.
        let away =
            |p: Point, q: Point, r: Point| (p[0] - 2. * q[0] + r[0]).hypot(p[1] - 2. * q[1] + r[1]);
        let most = away(a, b, c).max(away(b, c, d));
        let count = (most * 0.75 * 30.).sqrt().ceil().clamp(1., 48.) as usize;
        for k in 1..count {
            let t = k as f32 / count as f32;
            let u = 1. - t;
            self.push([0, 1].map(|i| {
                u * u * u * a[i] + 3. * u * u * t * b[i] + 3. * u * t * t * c[i] + t * t * t * d[i]
            }))?
        }
        self.push(d)
    }
    fn fill(&self) -> Option<(Metrics, Vec<u8>)> {
        let points = || self.lines.iter().flatten();
        let [left, low] = [0, 1].map(|i| points().map(|p| p[i]).fold(f32::MAX, f32::min).floor());
        let [right, top] = [0, 1].map(|i| points().map(|p| p[i]).fold(f32::MIN, f32::max).ceil());
        let (w, h) = (right - left, top - low);
        if self.lines.is_empty() || !(1. ..=SIDE).contains(&w) || !(1. ..=SIDE).contains(&h) {
            return None;
        }
        let (width, height) = (w as usize, h as usize);
        // Every row has room for what lies right of its last pixel.
        let row = width + 2;
        let mut sums = vec![0f32; row * height];
        for line in &self.lines {
            let [a, b] = line.map(|[x, y]| [(x - left).clamp(0., w), (top - y).clamp(0., h)]);
            if a[1] == b[1] {
                continue;
            }
            let (sign, a, b) = if a[1] < b[1] { (1., a, b) } else { (-1., b, a) };
            let slope = (b[0] - a[0]) / (b[1] - a[1]);
            let rows = sums.chunks_exact_mut(row).enumerate();
            for (y, cells) in rows.skip(a[1] as usize).take_while(|r| (r.0 as f32) < b[1]) {
                let (from, to) = (a[1].max(y as f32), b[1].min(y as f32 + 1.));
                let at = |v: f32| (a[0] + (v - a[1]) * slope).clamp(0., w);
                cover(cells, at(from), at(to), (to - from) * sign)
            }
        }
        let mut mask = Vec::with_capacity(width * height);
        for cells in sums.chunks_exact(row) {
            let mut sum = 0f32;
            mask.extend(cells[..width].iter().map(|v| {
                sum += v;
                (sum.abs() * 255.9).min(255.) as u8
            }))
        }
        let m = Metrics {
            xmin: left as i32,
            ymin: low as i32,
            width,
            height,
            advance_width: 0.,
        };
        Some((m, mask))
    }
}
/// Add a line that crosses a row of pixels: what lies right of it is covered.
fn cover(cells: &mut [f32], from: f32, to: f32, height: f32) {
    let (a, b) = (from.min(to), from.max(to));
    let (first, last) = (a as usize, b as usize);
    let mut add = |x: usize, share: f32, middle: f32| {
        // The middle says how much of this pixel lies left of the line.
        let v = share * height;
        if let Some([here, next]) = cells.get_mut(x..x + 2) {
            *here += v * (1. - middle);
            *next += v * middle
        }
    };
    if first == last {
        return add(first, 1., (a + b) / 2. - first as f32);
    }
    for x in first..=last {
        let (l, r) = (a.max(x as f32), b.min(x as f32 + 1.));
        add(x, (r - l) / (b - a), (l + r) / 2. - x as f32)
    }
}

#[cfg(test)]
mod tests;
