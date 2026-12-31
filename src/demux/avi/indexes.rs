//! Locate AVI chunks from legacy and OpenDML indexes.
use super::*;
type IndexEntry = (usize, u64, usize);

fn reset(layout: &mut Layout, states: &mut [State]) {
    for (t, s) in layout.tracks.iter_mut().zip(states.iter_mut()) {
        t.packets.clear();
        (s.units, s.bytes, s.gaps) = (0, 0, 0)
    }
}
/// List the chunks again from the old style index of a damaged file.
pub(super) fn indexed(
    input: &mut Input,
    layout: &mut Layout,
    states: &mut [State],
    (movi, place): (Option<u64>, u64),
) -> Option<Vec<Vec<(u64, u64, u32)>>> {
    let entries = legacy(input, place, states.len())?;
    let base = choose_base(input, &entries, bases(layout, &entries, movi))?;
    let mut chunks = vec![vec![]; states.len()];
    let mut lost = vec![];
    reset(layout, states);
    for (k, e) in entries.iter().enumerate() {
        if k % 1024 == 0 {
            index::active()?
        }
        let (t, s) = (&mut layout.tracks[e.0], &mut states[e.0]);
        let pos = (base + e.1 as i64).max(0) as u64 + 8;
        let there = holds(input, base, e);
        if !there && missing(t, s, &mut lost, pos..pos + e.2 as u64) {
            continue;
        }
        let broken = there && std::mem::take(&mut s.gaps) > 0;
        s.chunk(t, &mut chunks[e.0], (pos, e.2), broken)
    }
    if let Some(last) = lost.pop() {
        layout.holes.0.extend(lost);
        layout.holes.add(last)
    }
    Some(chunks)
}

fn missing(t: &Track, s: &mut State, lost: &mut Vec<Range<u64>>, range: Range<u64>) -> bool {
    let bytes = range.end - range.start;
    lost.push(range);
    s.gaps = 1;
    if !t.codec.audio() {
        return false;
    }
    s.units += 1;
    s.bytes += bytes;
    true
}

fn legacy(input: &mut Input, place: u64, count: usize) -> Option<Vec<IndexEntry>> {
    let index = input
        .get(place & ((1 << 40) - 1), (place >> 40) as usize)?
        .to_vec();
    let entries: Vec<IndexEntry> = index
        .as_chunks::<16>()
        .0
        .iter()
        .filter_map(|e| {
            let digit = |v: u8| v.is_ascii_digit().then(|| (v - 48) as usize);
            let i = digit(e[0])? * 10 + digit(e[1])?;
            (i < count && &e[2..4] != b"pc").then_some(())?;
            Some((i, le(e, 8)? as u64, le(e, 12)?))
        })
        .collect();

    Some(entries)
}
fn holds(input: &mut Input, base: i64, e: &IndexEntry) -> bool {
    let Some(pos) = base.checked_add(e.1 as i64).filter(|&p| p >= 0) else {
        return false;
    };
    let h = input.peek(pos as u64, 8);
    h.len() == 8
        && h[..2] == [48 + (e.0 / 10) as u8, 48 + (e.0 % 10) as u8]
        && le(h, 4) == Some(e.2)
}
fn bases(layout: &Layout, entries: &[IndexEntry], movi: Option<u64>) -> Vec<i64> {
    // Offsets count from the list or from the start of the file. If the
    // start is lost, a chunk that was found tells.
    let mut bases = vec![movi.unwrap_or(0) as i64, 0];
    for t in layout.tracks.iter() {
        for p in t.packets.iter().rev().take(2) {
            for e in entries
                .iter()
                .rev()
                .filter(|e| e.2 == p.size as usize)
                .take(20)
            {
                bases.push(p.pos as i64 - 8 - e.1 as i64)
            }
        }
    }

    bases
}
fn choose_base(input: &mut Input, entries: &[IndexEntry], bases: Vec<i64>) -> Option<i64> {
    let mut holds = |base: i64, e: &IndexEntry| holds(input, base, e);
    let step = (entries.len() / 40).max(1);
    let score = |base: i64, holds: &mut dyn FnMut(i64, &IndexEntry) -> bool| {
        entries
            .iter()
            .step_by(step)
            .filter(|e| holds(base, e))
            .count()
    };
    // Chunks of equal size fit at several places. The first guess is best.
    let (mut best, mut base) = (0, 0);
    for b in bases {
        let n = score(b, &mut holds);
        if n > best {
            (best, base) = (n, b)
        }
    }

    (best > 0).then_some(base)
}
/// A chunk that an index lists.
struct Entry {
    stream: usize,
    /// Where its data begins.
    pos: u64,
    size: usize,
    key: bool,
}
/// The index of an undamaged file.
pub(super) struct List {
    start: Reader,
    entries: Vec<Entry>,
    end: f64,
}
impl List {
    pub(super) fn read(reader: &Reader, input: &mut Input) -> Option<Self> {
        let mut entries = Self::extended(reader, input)?;
        if entries.is_empty() {
            entries = Self::old(reader, input)?;
        }
        entries.sort_by_key(|e| e.pos);
        Self::validate(reader, input, &entries)?;
        let mut start = reader.clone();
        start.chunks.fill(vec![]);
        for (t, s) in start.layout.tracks.iter_mut().zip(&mut start.states) {
            t.packets.clear();
            (s.units, s.bytes, s.gaps) = (0, 0, start.gaps)
        }
        let mut new = Self {
            start,
            entries,
            end: 0.,
        };
        new.end = new.at(u64::MAX).last();
        Some(new)
    }

    fn stream(b: &[u8], count: usize) -> Option<usize> {
        let digit = |v: u8| v.is_ascii_digit().then(|| (v - 48) as usize);
        Some(digit(b[0])? * 10 + digit(b[1])?).filter(|&i| i < count && &b[2..4] != b"pc")
    }
    fn extended(reader: &Reader, input: &mut Input) -> Option<Vec<Entry>> {
        let count = reader.states.len();
        let mut entries = vec![];
        for &(pos, size) in &reader.more {
            // Offsets count from a place that every part names.
            let b = input.get(pos, size.min(32 << 20))?;
            let base = le(b, 20)? as u64 | (le(b, 24)? as u64) << 32;
            let i = Self::stream(b.get(16..20)?, count)?;
            if short(b, 8)? != 2 || b[11] != 1 {
                return None;
            }
            for e in b.get(32..)?.as_chunks::<8>().0.iter().take(le(b, 12)?) {
                let size = le(e, 4)?;
                entries.push(Entry {
                    stream: i,
                    pos: base.checked_add(le(e, 0)? as u64)?,
                    size: size & 0x7fff_ffff,
                    key: size >> 31 == 0,
                })
            }
            if entries.len() > COUNT {
                return None;
            }
        }

        Some(entries)
    }

    fn old_index(input: &mut Input, mut pos: u64) -> Option<(u64, usize)> {
        let size = loop {
            let h = input.get(pos, 8)?;
            let n = le(h, 4)?;
            match &h[..4] {
                b"idx1" => break n,
                b"JUNK" | b"LIST" => pos += (8 + n + n % 2) as u64,
                _ => return None,
            }
        };

        Some((pos, size))
    }
    fn old(reader: &Reader, input: &mut Input) -> Option<Vec<Entry>> {
        let mut entries = vec![];

        let (pos, size) = Self::old_index(input, reader.after)?;
        for e in input.get(pos + 8, size)?.as_chunks::<16>().0 {
            if let Some(i) = Self::stream(e, reader.states.len()) {
                entries.push(Entry {
                    stream: i,
                    pos: le(e, 8)? as u64,
                    size: le(e, 12)?,
                    key: le(e, 4)? & 16 != 0,
                })
            }
        }
        // Offsets count from the list or from the start of the file.
        let firsts = reader.chunks.iter().flat_map(|c| c.first());
        let first = firsts.map(|c| c.1).min()?;
        let own = entries.iter().find(|e| e.size > 0)?.pos;
        for e in &mut entries {
            e.pos = (e.pos + first).checked_sub(own)?
        }

        Some(entries)
    }
    fn validate(reader: &Reader, input: &mut Input, entries: &[Entry]) -> Option<()> {
        // It has to be the index of this file.
        let mut holds = |e: &Entry| {
            let h = input.peek(e.pos.saturating_sub(8), 8);
            h.len() == 8
                && Self::stream(h, reader.states.len()) == Some(e.stream)
                && le(h, 4) == Some(e.size)
        };
        for part in entries.chunks((entries.len() / 12).max(1)) {
            if !holds(&part[0]) || !holds(part.last()?) {
                return None;
            }
        }
        for (i, known) in reader.chunks.iter().enumerate() {
            let mut listed = entries.iter().filter(|e| e.stream == i && e.size > 0);
            let same = |c: &(u64, u64, u32)| {
                let e = listed.next();
                e.is_some_and(|e| e.pos == c.1 && e.size == c.2 as usize)
            };
            if !known.iter().all(same) {
                return None;
            }
        }

        Some(())
    }
    /// Reads from the chunk with this data on.
    fn at(&self, pos: u64) -> Reader {
        let mut new = self.start.clone();
        for e in self.entries.iter().take_while(|e| e.pos < pos) {
            let s = &mut new.states[e.stream];
            s.units += 1;
            s.bytes += e.size as u64
        }
        new.pos = pos.saturating_sub(8);
        new
    }
}
impl Index for List {
    fn from(&self, _: &mut Input, time: f64) -> Option<(Box<dyn Walk>, bool)> {
        let tracks = &self.start.layout.tracks;
        let video = tracks.iter().position(|t| t.codec.video())?;
        let mut state = self.start.states[video].clone();
        let mut place = None;
        for e in self.entries.iter().filter(|e| e.stream == video) {
            if place.is_some() && state.time(&tracks[video]) > time {
                break;
            }
            if e.key || place.is_none() || tracks[video].codec.intra() {
                place = Some((e.pos, state.units > 0))
            }
            state.units += 1
        }
        let (pos, inside) = place?;
        // Sound that belongs to the first picture comes before it.
        let pos = match inside {
            true => pos,
            false => self.entries.first()?.pos,
        };
        Some((Box::new(self.at(pos)), inside))
    }
    fn end(&self) -> f64 {
        self.end
    }
}
