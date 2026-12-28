//! MXF, SMPTE ST 377: files of cameras and editing systems. Everything is a
//! key of 16 bytes with a length and a value. The values are walked from the
//! front, so that files which still grow or lost their end play as well.
//! Index tables only tell the size of units and the length of the programme.
use super::*;
use crate::{
    camera::{dv as tape, prores, vc3},
    mix,
};
use std::collections::HashMap;

/// What all keys begin with.
const LABEL: [u8; 4] = [6, 0x0e, 0x2b, 0x34];
/// The beginning of a partition, except its kind.
const PARTITION: [u8; 13] = [6, 0x0e, 0x2b, 0x34, 2, 5, 1, 1, 0x0d, 1, 2, 1, 1];
const RUN_IN: usize = 1 << 16;
/// The key of a part of the file.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Partition,
    Metadata,
    Index,
    System,
    Essence,
    /// Essence that only a key can open.
    Secret,
    Fill,
    Other,
}
fn kind(k: &[u8]) -> Option<Kind> {
    if k.len() < 16 || k[..4] != LABEL {
        return None;
    }
    let place = &k[8..12];
    Some(match (k[4], k[5]) {
        (1, 2)
            if matches!(
                place,
                [0x0d, 1, 3, 1] | [0x0e, 4, 3, 1] | [0x0e, 0x0f, 3, 1]
            ) =>
        {
            Kind::Essence
        }
        (2, 4) if k[8..15] == [0x0d, 1, 3, 1, 2, 0x7e, 1] => Kind::Secret,
        (2, _) if place == [0x0d, 1, 3, 1] => Kind::System,
        (2, 5) if k[8..13] == PARTITION[8..] && matches!(k[13], 2..=4) => Kind::Partition,
        (2, 0x53) if k[8..14] == [0x0d, 1, 2, 1, 1, 0x10] => Kind::Index,
        (2, 0x53 | 0x13) if place == [0x0d, 1, 1, 1] => Kind::Metadata,
        (1, 1) if k[8..12] == [3, 1, 2, 0x10] => Kind::Fill,
        (1..=5, _) => Kind::Other,
        _ => return None,
    })
}
/// Kind of a value, the size of its header and its length.
fn header(b: &[u8]) -> Option<(Kind, u64, u64)> {
    let kind = kind(b)?;
    let first = *b.get(16)?;
    if first < 128 {
        return Some((kind, 17, first as u64));
    }
    let n = (first & 127) as usize;
    if n == 0 || n > 8 {
        return None;
    }
    let length = number(b.get(17..17 + n)?);
    (length < 1 << 60).then_some((kind, 17 + n as u64, length))
}
/// Size of a value whose key is no label at all.
fn foreign(b: &[u8]) -> Option<u64> {
    let mut b: [u8; 32] = b.try_into().ok()?;
    if b[..16].iter().all(|&v| v == 0) {
        return None;
    }
    b[..16].copy_from_slice(&[6, 0x0e, 0x2b, 0x34, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
    header(&b).map(|h| h.1 + h.2).filter(|&n| n < 1 << 24)
}
pub fn start(b: &[u8]) -> Option<usize> {
    let end = b.len().min(RUN_IN + 17);
    b[..end]
        .windows(17)
        .position(|w| w[..13] == PARTITION && w[13] == 2)
}
/// One set of properties, found by its number and the numbers of these.
struct Set {
    kind: u8,
    values: HashMap<u16, Vec<u8>>,
}
impl Set {
    fn get(&self, tag: u16) -> Option<&[u8]> {
        self.values.get(&tag).map(|v| &v[..])
    }
    fn word(&self, tag: u16) -> Option<usize> {
        self.get(tag)
            .filter(|b| !b.is_empty() && b.len() <= 4)
            .map(|b| number(b) as usize)
    }
    fn long(&self, tag: u16) -> Option<i64> {
        self.get(tag)
            .filter(|b| b.len() == 8)
            .map(|b| number(b) as i64)
    }
    fn ratio(&self, tag: u16) -> Option<f64> {
        let b = self.get(tag).filter(|b| b.len() == 8)?;
        let (a, b) = (number(&b[..4]) as i32, number(&b[4..]) as i32);
        (a > 0 && b > 0).then(|| a as f64 / b as f64)
    }
    fn text(&self, tag: u16) -> String {
        let words = self.get(tag).unwrap_or_default().as_chunks::<2>().0;
        let words = words.iter().map(|b| u16::from_be_bytes(*b));
        let words: Vec<_> = words.take_while(|&v| v != 0).take(1024).collect();
        String::from_utf16_lossy(&words)
    }
    /// The references in a list.
    fn list(&self, tag: u16) -> Vec<&[u8]> {
        let b = self.get(tag).and_then(|b| b.get(8..)).unwrap_or_default();
        b.chunks_exact(16).collect()
    }
}
/// Properties with the local numbers and lengths of two bytes each.
fn values(b: &[u8]) -> HashMap<u16, Vec<u8>> {
    let mut out = HashMap::new();
    let mut b = b;
    while b.len() >= 4 {
        let tag = u16::from_be_bytes([b[0], b[1]]);
        let n = u16::from_be_bytes([b[2], b[3]]) as usize;
        let Some(v) = b.get(4..4 + n) else { break };
        out.insert(tag, v.to_vec());
        b = &b[4 + n..]
    }
    out
}
struct Piece {
    pos: u64,
    size: u64,
    /// Number of the edit unit in a frame wrapped file.
    unit: u64,
    broken: bool,
}
/// All essence with one key in one container of the file.
struct Stream {
    container: usize,
    key: [u8; 16],
    secret: bool,
    pieces: Vec<Piece>,
    next: u64,
}
impl Stream {
    fn number(&self) -> u32 {
        number(&self.key[12..]) as u32
    }
    /// Pictures 'v', sound 'a' or data 'd'.
    fn class(&self) -> char {
        match self.key[12] {
            // Compound items hold the frames of DV.
            5 | 0x15 | 0x18 => 'v',
            6 | 0x16 => 'a',
            7 | 0x17 => 'd',
            _ => '?',
        }
    }
}
/// What the walk through a file finds.
#[derive(Default)]
struct Found {
    sets: HashMap<Vec<u8>, Set>,
    /// The first and the last description of what made the file.
    makers: Vec<Vec<u8>>,
    streams: Vec<Stream>,
    /// Size of a unit by container, where it is constant.
    sizes: HashMap<usize, usize>,
    /// Edit units and seconds which index tables describe.
    units: u64,
    seconds: f64,
    footer: u64,
}
/// Follows the number of the edit unit over gaps.
#[derive(Default)]
struct Clock {
    /// Beginning of a gap that has just been passed.
    gap: Option<u64>,
    /// Position of the first essence.
    first: Option<u64>,
    /// Unit and counter of the last system item.
    counter: Option<(u64, u16)>,
    /// One more than the highest unit.
    units: u64,
}
impl Clock {
    /// The unit at which the file goes on after a gap that ends here.
    fn resume(&self, start: u64, pos: u64, count: Option<u16>) -> u64 {
        let first = self.first.unwrap_or(start);
        let guess = if self.units > 0 && start > first {
            let pace = (start - first) as f64 / self.units as f64;
            self.units + ((pos - start) as f64 / pace).round() as u64
        } else {
            self.units
        };
        let (Some(now), Some((unit, before))) = (count, self.counter) else {
            return guess;
        };
        // The counter starts again after 65536 units.
        let exact = unit + now.wrapping_sub(before) as u64;
        exact + (guess.saturating_sub(exact) + 32768) / 65536 * 65536
    }
}
fn walk(input: &mut Input, layout: &mut Layout) -> Option<Found> {
    let mut f = Found::default();
    let mut clock = Clock::default();
    let mut container = 0;
    let head = input.peek(0, RUN_IN + 32);
    let run = start(head).unwrap_or(0) as u64;
    let mut pos = run;
    let mut budget = 256usize << 20;
    let mut total = 0;
    while pos + 17 <= input.len {
        index::active()?;
        let len = input.len;
        let b = input.peek(pos, 32);
        let key: Option<[u8; 16]> = b.get(..16).and_then(|b| b.try_into().ok());
        // A length beyond the end is that of the last value, or damage.
        let end = len.max(f.footer + run);
        let known = header(b).filter(|h| match h.0 {
            Kind::Essence | Kind::Secret => true,
            _ => pos + h.1 + h.2 <= end,
        });
        let Some(((kind, head, size), key)) = known.zip(key) else {
            // Avid adds sets with keys of its own.
            if let Some(next) = foreign(b).map(|n| pos + n)
                && header(input.peek(next, 32)).is_some()
            {
                pos = next;
                continue;
            }
            layout.damaged = true;
            clock.gap.get_or_insert(pos);
            pos = input.find(pos + 1, input.len, 32, |b| {
                let sure = |k| !matches!(k, Kind::Other);
                header(b).is_some_and(|h| sure(h.0) && h.2 < 1 << 40)
            })?;
            continue;
        };
        let from = pos + head;
        let next = from + size;
        let mut read = |input: &mut Input, most: usize| {
            let n = (size as usize).min(most);
            budget = budget.checked_sub(n)?;
            input.get(from, n).map(<[u8]>::to_vec)
        };
        match kind {
            Kind::Partition => {
                if let Some(b) = read(input, 88).filter(|b| b.len() >= 64) {
                    f.footer = f.footer.max(number(&b[24..32]));
                    let id = number(&b[60..64]) as usize;
                    if id > 0 {
                        container = id
                    }
                }
            }
            Kind::Metadata => {
                if let Some(b) = read(input, 1 << 20) {
                    let set = Set {
                        kind: key[14],
                        values: values(&b),
                    };
                    // Later copies of the metadata are more complete.
                    if let Some(id) = set.get(0x3c0a).map(<[u8]>::to_vec) {
                        if set.kind == 0x30 && !f.makers.contains(&id) {
                            f.makers.push(id.clone())
                        }
                        if f.sets.len() < 1 << 18 {
                            f.sets.insert(id, set);
                        }
                    }
                }
            }
            Kind::Index => {
                if let Some(b) = read(input, 1 << 16) {
                    let set = Set {
                        kind: 0,
                        values: values(&b),
                    };
                    if let (Some(id), Some(n)) = (set.word(0x3f07), set.word(0x3f05))
                        && n > 0
                    {
                        f.sizes.entry(id).or_insert(n);
                    }
                    let length = |tag| set.long(tag).filter(|v| (0..1 << 40).contains(v));
                    if let (Some(a), Some(n)) = (length(0x3f0c), length(0x3f0d)) {
                        f.units = f.units.max((a + n) as u64);
                        if let Some(rate) = set.ratio(0x3f0b) {
                            f.seconds = f.seconds.max((a + n) as f64 / rate)
                        }
                    }
                }
            }
            Kind::System if matches!(key[12], 4 | 0x14) && key[13] == 1 && key[14] == 1 => {
                let count = read(input, 7).filter(|b| key[12] == 4 && b.len() == 7);
                let count = count.map(|b| u16::from_be_bytes([b[5], b[6]]));
                if let Some(at) = clock.gap.take() {
                    clock.units = clock.resume(at, pos, count);
                    for s in &mut f.streams {
                        s.next = clock.units
                    }
                }
                if let Some(count) = count {
                    clock.counter = Some((clock.units, count))
                }
            }
            Kind::Essence | Kind::Secret => {
                if let Some(at) = clock.gap.take() {
                    clock.units = clock.resume(at, pos, None);
                    for s in &mut f.streams {
                        s.next = clock.units
                    }
                }
                clock.first.get_or_insert(pos);
                total += 1;
                let secret = kind == Kind::Secret;
                let place = f
                    .streams
                    .iter()
                    .position(|s| s.container == container && s.key == key);
                let place = match place {
                    Some(i) => i,
                    None if f.streams.len() < 256 => {
                        f.streams.push(Stream {
                            container,
                            key,
                            secret,
                            pieces: vec![],
                            next: clock.units.saturating_sub(1),
                        });
                        f.streams.len() - 1
                    }
                    None => return None,
                };
                let s = &mut f.streams[place];
                let broken = s.pieces.last().is_some_and(|p| p.unit + 1 != s.next);
                s.pieces.push(Piece {
                    pos: from,
                    size,
                    unit: s.next,
                    broken,
                });
                s.next += 1;
                clock.units = clock.units.max(s.next)
            }
            Kind::Fill if size > 8192 => layout.padding.push(from..next),
            _ => (),
        }
        if total > COUNT {
            return None;
        }
        pos = next
    }
    let end = pos.max(if f.footer > 0 { f.footer + run + 17 } else { 0 });
    if end > input.len {
        layout.truncated(input.len, end)
    }
    Some(f)
}
/// One track of the file's own package.
struct Entry<'a> {
    /// The description of its essence, if any.
    about: Option<&'a Set>,
    stream: usize,
    /// Edit units per second and the first one to show.
    rate: f64,
    origin: f64,
    /// Seconds, or zero if not known.
    duration: f64,
    name: String,
}
/// Connect the tracks with what the file holds of them.
fn entries(f: &Found) -> Vec<Entry<'_>> {
    let find = |id: &[u8]| f.sets.get(id);
    let mut out: Vec<Entry> = vec![];
    let mut packages: Vec<_> = f.sets.iter().filter(|s| s.1.kind == 0x37).collect();
    packages.sort_by_key(|p| p.0);
    for (_, package) in packages {
        let Some(root) = package.get(0x4701).and_then(find) else {
            continue;
        };
        let parts: Vec<&Set> = root.list(0x3f01).into_iter().filter_map(find).collect();
        let parts = if parts.is_empty() { vec![root] } else { parts };
        let held = f
            .sets
            .values()
            .find(|s| s.kind == 0x23 && s.get(0x2701) == package.get(0x4401));
        let container = held.and_then(|s| s.word(0x3f07));
        for track in package.list(0x4403).into_iter().filter_map(find) {
            let id = track.word(0x4801);
            let number = track.word(0x4804).unwrap_or(0) as u32;
            let part = parts
                .iter()
                .find(|p| p.word(0x3006).is_some_and(|n| Some(n) == id))
                .or(parts.first().filter(|_| parts.len() == 1));
            let class = part.map_or('?', |p| {
                if p.get(0x3203).is_some() {
                    'v'
                } else if p.get(0x3d03).is_some() {
                    'a'
                } else {
                    'd'
                }
            });
            let fits = |s: &Stream| container.is_none_or(|c| c == s.container);
            let mut streams = f.streams.iter().enumerate().filter(|(_, s)| fits(s));
            // Some writers leave the number out.
            let stream = streams
                .clone()
                .find(|(_, s)| !s.secret && number > 0 && s.number() == number)
                .or_else(|| {
                    let same = streams.clone().filter(|(_, s)| s.class() == class);
                    let alone = same.count() == 1;
                    streams.find(|(_, s)| alone && s.class() == class)
                });
            let Some((stream, _)) = stream else { continue };
            if out.iter().any(|e| e.stream == stream) {
                continue;
            }
            let sequence = track.get(0x4803).and_then(find);
            let units = |s: Option<&Set>| s.and_then(|s| s.long(0x0202)).filter(|&n| n > 0);
            let units = units(sequence).or(part.and_then(|p| p.long(0x3002)));
            let rate = track.ratio(0x4b01).unwrap_or(0.);
            let units = units.filter(|n| (1..1 << 40).contains(n)).unwrap_or(0);
            let origin = track.long(0x4b02).filter(|n| (1..1000).contains(n));
            out.push(Entry {
                about: part.copied(),
                stream,
                rate,
                origin: origin.unwrap_or(0) as f64,
                duration: if rate > 0. { units as f64 / rate } else { 0. },
                name: track.text(0x4802),
            })
        }
    }
    // What the metadata does not mention, or everything without metadata.
    for (i, s) in f.streams.iter().enumerate() {
        if !out.iter().any(|e| e.stream == i) && matches!(s.class(), 'v' | 'a') {
            out.push(Entry {
                about: None,
                stream: i,
                rate: 0.,
                origin: 0.,
                duration: 0.,
                name: String::new(),
            })
        }
    }
    out.sort_by_key(|e| e.stream);
    out
}
/// Eight bytes of a label from the ninth on tell what it means.
fn label(s: Option<&Set>, tag: u16) -> [u8; 8] {
    let b = s.and_then(|s| s.get(tag)).filter(|b| b.len() == 16);
    b.map_or([0; 8], |b| b[8..].try_into().unwrap())
}
/// Codec of the pictures from their description and the first of them.
fn pictures(about: Option<&Set>, b: &[u8]) -> (Codec, Vec<u8>, &'static str) {
    let coding = label(about, 0x3201);
    let container = label(about, 0x3004);
    let named = |c| (c, vec![], "");
    if tape::begins(b) && tape::system(b, None).is_some() {
        return named(Codec::Dv);
    }
    if vc3::header(b).is_some() {
        return named(Codec::Dnx);
    }
    if b.get(4..8) == Some(b"icpf") {
        let list = [b"apco", b"apcs", b"apcn", b"apch", b"ap4h", b"ap4x"];
        let name = match coding {
            [4, 1, 2, 2, 3, 6, n @ 1..=6, _] => list[n as usize - 1].to_vec(),
            _ => vec![],
        };
        return (Codec::Prores, name, "");
    }
    if b.starts_with(&[0xff, 0x4f, 0xff, 0x51]) {
        return named(Codec::Other("JPEG 2000".into()));
    }
    let codes = b.windows(4).take(64).filter(|w| w[..3] == [0, 0, 1]);
    let first = codes.map(|w| w[3]).find(|v| *v != 0);
    let hevc = container[..4] == [0x0e, 0x15, 0, 4] || raw::is_hevc(b);
    match (coding, first) {
        ([4, 1, 2, 2, 1, 0x20, ..], _) | (_, Some(0xb0 | 0xb5)) => {
            named(Codec::Other("MPEG-4 Part 2".into()))
        }
        ([4, 1, 2, 2, 1, 0x31 | 0x32, ..], _) => named(Codec::Avc),
        (_, Some(0xb3 | 0xb8)) => named(Codec::Mpeg),
        (_, Some(_)) if hevc => named(Codec::Hevc),
        ([4, 1, 2, 2, 1, ..], _) => named(Codec::Mpeg),
        ([4, 1, 2, 2, 2, ..], _) => named(Codec::Dv),
        ([4, 1, 2, 2, 3, 1, ..], _) => named(Codec::Other("JPEG 2000".into())),
        ([4, 1, 2, 2, 3, 2, ..], _) | ([4, 1, 2, 2, 0x71, ..], _) => named(Codec::Dnx),
        ([4, 1, 2, 2, 3, 6, ..], _) => named(Codec::Prores),
        ([4, 1, 2, 2, 3, 9, ..], _) => named(Codec::Other("FFV1".into())),
        ([4, 1, 2, 2, 4, ..], _) => named(Codec::Vc1),
        (_, Some(_)) if container[5] == 0x10 => named(Codec::Avc),
        (_, Some(_)) if container[5] == 4 => named(Codec::Mpeg),
        _ => plain(about, coding, container),
    }
}
/// Uncompressed pictures.
fn plain(
    about: Option<&Set>,
    coding: [u8; 8],
    container: [u8; 8],
) -> (Codec, Vec<u8>, &'static str) {
    let word = |tag| about.and_then(|a| a.word(tag));
    let avid = coding[0] == 0x0e;
    let raw = container[5] == 5 || coding[..4] == [4, 1, 2, 1] || avid;
    if let Some(layout) = about.and_then(|a| a.get(0x3401)).filter(|b| b.len() == 16) {
        let end = layout.chunks(2).position(|p| p[0] == 0).unwrap_or(8);
        let four = match &layout[..2 * end] {
            [b'R', 8, b'G', 8, b'B', 8] => Some(*b"RGB3"),
            [b'B', 8, b'G', 8, b'R', 8] => Some(*b"BGR3"),
            [b'R', 8, b'G', 8, b'B', 8, b'A' | b'F', 8] => Some(*b"RGBA"),
            [b'B', 8, b'G', 8, b'R', 8, b'A' | b'F', 8] => Some(*b"BGRA"),
            [b'A' | b'F', 8, b'R', 8, b'G', 8, b'B', 8] => Some(*b"ARGB"),
            [b'A' | b'F', 8, b'B', 8, b'G', 8, b'R', 8] => Some(*b"ABGR"),
            [b'A' | b'Y', 8] => Some(*b"Y800"),
            _ => None,
        };
        if let Some(four) = four {
            return (Codec::Raw(four), vec![], "");
        }
    } else if raw && word(0x3302).unwrap_or(2) == 2 {
        let four = match (coding, word(0x3301)) {
            ([4, 1, 2, 1, 1, 2, 2, _], _) | (_, Some(10)) => *b"v210",
            ([4, 1, 2, 1, 1, 2, 1, 2], _) => *b"YUY2",
            _ => *b"UYVY",
        };
        return (Codec::Raw(four), vec![], "");
    }
    let name = match raw {
        true => "Unusual uncompressed video",
        _ => "Unknown video",
    };
    (Codec::Other(name.into()), vec![], "")
}
/// Bytes of an uncompressed picture.
fn measure(four: &[u8; 4], w: usize, h: usize) -> usize {
    match four {
        b"RGB3" | b"BGR3" => w * h * 3,
        b"RGBA" | b"BGRA" | b"ARGB" | b"ABGR" => w * h * 4,
        b"Y800" => w * h,
        b"v210" => w.div_ceil(48) * 128 * h,
        _ => w.next_multiple_of(2) * 2 * h,
    }
}
/// Colours in the numbers of ITU-T H.273.
fn signal(about: &Set) -> Option<Signal> {
    let code = |tag, group, list: &[usize]| {
        let l = label(Some(about), tag);
        let known = l[..5] == [4, 1, 1, 1, group];
        let v = known.then(|| list.get((l[5] as usize).wrapping_sub(1)));
        v.flatten().copied().unwrap_or(2)
    };
    let mut s = Signal {
        primaries: code(0x3219, 3, &[6, 5, 1, 9, 10, 12, 2, 10, 2, 11]),
        transfer: code(0x3210, 1, &[4, 1, 7, 1, 12, 8, 17, 11, 14, 16, 18]),
        matrix: code(0x321a, 2, &[5, 1, 7, 8, 0, 9]),
        full: false,
    };
    let bits = about.word(0x3301).filter(|n| (8..=16).contains(n));
    if let (Some(bits), Some(0), Some(white)) = (bits, about.word(0x3304), about.word(0x3305)) {
        s.full = white + 1 == 1 << bits
    }
    (s.primaries != 2 || s.transfer != 2 || s.matrix != 2 || s.full).then_some(s)
}
/// Parameter sets of AVC-Intra, which leaves out what the class prescribes.
pub fn intra(class: usize, h: usize, interlaced: bool) -> Vec<u8> {
    let scan = if interlaced && h > 720 { 'i' } else { 'p' };
    let name = format!("{class} {}{scan} ", if h > 720 { 1080 } else { 720 });
    let list = include_str!("avci.txt").lines();
    let mut out = vec![];
    for set in list
        .filter_map(|l| l.strip_prefix(&name[..]))
        .flat_map(str::split_whitespace)
    {
        out.extend([0, 0, 0, 1]);
        out.extend((0..set.len() / 2).map(|i| u8::from_str_radix(&set[2 * i..][..2], 16).unwrap()))
    }
    out
}
/// Whether a value of the file holds many units, as the container's label
/// says. Otherwise it is one frame.
fn clipped(e: &Entry, s: &Stream) -> bool {
    let c = label(e.about, 0x3004);
    let wrap = match c[5] {
        6 => match c[6] {
            1 | 3 => 1,
            2 | 4 => 2,
            _ => 0,
        },
        1 | 2 | 4 | 5 | 7 | 0x0f | 0x10 => c[7],
        _ => c[6],
    };
    match wrap {
        1 | 2 if c[..4] == [0x0d, 1, 3, 1] => wrap == 2,
        _ => s.pieces.len() == 1 || (s.pieces.len() as f64) < e.duration * e.rate * 0.7,
    }
}
/// Size of the picture that begins with these bytes, if they tell.
fn extent(codec: &Codec, b: &[u8]) -> Option<usize> {
    match codec {
        Codec::Dv => tape::system(b, None)
            .filter(|_| tape::begins(b))
            .map(|s| s.size),
        Codec::Dnx => vc3::header(b).map(|h| h.size),
        Codec::Prores => {
            prores::header(b).filter(|_| b[4..8] == *b"icpf")?;
            Some(number(&b[..4]) as usize)
        }
        _ => None,
    }
}
/// The pictures of a track.
fn video(input: &mut Input, layout: &mut Layout, f: &Found, e: &Entry) -> Option<Track> {
    let s = &f.streams[e.stream];
    let head = s.pieces.iter().take(64).find_map(|p| {
        let b = input.peek(p.pos, (p.size as usize).min(1 << 16));
        b.iter().take(64).any(|&v| v != 0).then(|| b.to_vec())
    });
    let head = head.unwrap_or_default();
    let (codec, private, tag) = if s.secret {
        (Codec::Other("Encrypted video".into()), vec![], "")
    } else {
        pictures(e.about, &head)
    };
    let mut t = Track::new(codec, tag);
    t.private = private;
    t.name = e.name.clone();
    let word = |tag| e.about.and_then(|a| a.word(tag)).unwrap_or(0);
    let (w, mut h) = (word(0x3203).min(1 << 16), word(0x3202).min(1 << 16));
    let scan = word(0x320c);
    t.interlaced = matches!(scan, 1 | 3);
    if scan == 1 {
        h *= 2
    }
    t.size = [w, h];
    t.signal = e.about.and_then(signal);
    let own = e.about.and_then(|a| a.ratio(0x3001));
    let rate = Some(e.rate).filter(|r| (1. ..=1000.).contains(r)).or(own);
    let rate = rate.filter(|r| (1. ..=1000.).contains(r)).unwrap_or(25.);
    t.fps = match t.codec {
        // Without a description only the pictures tell their rate.
        Codec::Dv if e.rate == 0. => tape::system(&head, None)?.fps,
        _ => rate,
    };
    let coding = label(e.about, 0x3201);
    if t.codec == Codec::Avc && coding[..6] == [4, 1, 2, 2, 1, 0x32] {
        // Classes 50 and 100 differ in the seventh byte of the label.
        let class = if coding[6] == 0x21 || w < 1920 && w != 1280 {
            50
        } else {
            100
        };
        if !head
            .windows(4)
            .any(|w| w[..3] == [0, 0, 1] && w[3] & 31 == 7)
        {
            t.private = intra(class, h, scan != 0)
        }
    }
    let clip = clipped(e, s);
    let constant = f.sizes.get(&s.container).copied().filter(|_| clip);
    let step = 1. / t.fps;
    let (whole, intra) = (!t.codec.video(), t.codec.intra());
    let mut packets = vec![];
    // Fails if there are too many.
    let mut put = |pos: u64, size: u64, unit: u64, broken: bool| {
        let mut p = Packet::new(pos, size as usize, (unit as f64 - e.origin) * step);
        p.length = step as f32;
        p.key = intra || whole;
        p.broken = broken;
        packets.push(p);
        (packets.len() <= COUNT).then_some(())
    };
    let own = matches!(t.codec, Codec::Dv | Codec::Dnx | Codec::Prores);
    let four = match t.codec {
        Codec::Raw(four) => Some(measure(&four, w, h)),
        _ => None,
    };
    let mut unit = 0;
    let end = input.len;
    if !clip && !own {
        for p in &s.pieces {
            if p.size > 0 && p.size < 1 << 28 && p.pos + p.size <= end {
                put(p.pos, p.size, p.unit, p.broken)?
            }
        }
    } else if own {
        for p in &s.pieces {
            if !clip {
                unit = p.unit
            }
            let (mut at, stop) = (p.pos, (p.pos + p.size).min(end));
            let mut broken = p.broken;
            let mut usual = constant.unwrap_or(0) as u64;
            while at + 640 <= stop {
                index::active()?;
                let size = extent(&t.codec, input.peek(at, 640)).map(|n| n as u64);
                let Some(size) = size.filter(|&n| n >= 640) else {
                    if !clip {
                        break;
                    }
                    layout.damaged = true;
                    broken = true;
                    let next = match constant {
                        Some(n) => Some(at + n as u64),
                        None => input.find(at + 1, stop, 640, |b| extent(&t.codec, b).is_some()),
                    };
                    let Some(next) = next else { break };
                    unit += (next - at).div_ceil(usual.max(1 << 14)).max(1);
                    at = next;
                    continue;
                };
                if at + size > stop && at + size > end {
                    break;
                }
                put(at, size.min(stop - at), unit, broken)?;
                broken = false;
                unit += 1;
                usual = constant.map_or(size, |n| n as u64);
                at += usual
            }
        }
    } else if let Some(size) = constant.or(four).filter(|&n| n > 0) {
        for p in &s.pieces {
            let stop = (p.pos + p.size).min(end);
            for at in (p.pos..stop).step_by(size) {
                if at + size as u64 <= stop {
                    put(at, size as u64, unit, false)?
                }
                unit += 1
            }
        }
    } else if let Some(mut framer) = frames::Framer::new(&t.codec) {
        let mut chunks = vec![];
        let mut base = 0;
        for p in &s.pieces {
            let (mut at, stop) = (p.pos, (p.pos + p.size).min(end));
            while at < stop {
                index::active()?;
                let n = (stop - at).min(1 << 16);
                let b = input.get(at, n as usize)?;
                if n > 4096 && b.iter().all(|&v| v == 0) {
                    framer.mark(f64::NAN, true)
                }
                framer.push(b)?;
                chunks.push((base, at, n as u32));
                (at, base) = (at + n, base + n)
            }
        }
        t.joined = Some(Joined::Chunks(chunks));
        framer.finish(&mut t, rate)?;
        return Some(t);
    }
    t.packets = packets;
    if t.codec.video() && !t.codec.intra() && frames::order(input, &mut t).is_none() {
        index::active()?
    }
    Some(t)
}
/// Codec of the sound from its label, nothing for samples.
fn compression(about: Option<&Set>) -> Option<Codec> {
    let coding = label(about, 0x3d06);
    let container = label(about, 0x3004);
    let other = |s: &str| Some(Codec::Other(s.into()));
    match (coding, container) {
        ([4, 2, 2, 2, 3, 2, 1, _], _) => Some(Codec::Dolby),
        ([4, 2, 2, 2, 3, 2, 0x1c, _], _) => other("Dolby E"),
        ([4, 2, 2, 2, 3, 2, ..], _) => Some(Codec::Mpa),
        ([4, 2, 2, 2, 3, 3, ..] | [4, 2, 2, 2, 4, 3 | 4, ..], _) => Some(Codec::Aac),
        (_, [0x0d, 1, 3, 1, 2, 4, 0x40..=0x5f, _]) => Some(Codec::Mpa),
        (_, [0x0d, 1, 3, 1, 2, 0x16..=0x18, ..]) => Some(Codec::Aac),
        _ => None,
    }
}
/// The sound of a track. Several voices in one track become pairs.
fn sound(input: &mut Input, f: &Found, e: &Entry) -> Option<Vec<Track>> {
    let s = &f.streams[e.stream];
    let word = |tag| e.about.and_then(|a| a.word(tag));
    let rate = |tag| e.about.and_then(|a| a.ratio(tag));
    let rate = rate(0x3d03).or(rate(0x3001).filter(|r| *r > 4000.));
    let rate = rate.unwrap_or(48000.).round() as usize;
    // Elements of D-10 hold eight channels in the words of AES3.
    let digital = s.key[12] == 6 && s.key[14] == 0x10;
    let channels = word(0x3d07).unwrap_or(if digital { 8 } else { 1 });
    let channels = channels.clamp(1, 64);
    let bits = word(0x3d01).filter(|n| (8..=32).contains(n)).unwrap_or(16);
    let mut t = Track::new(Codec::Pcm, "");
    t.name = e.name.clone();
    (t.rate, t.channels) = (rate, channels);
    let end = input.len;
    let units = |unit: u64| {
        let fps = if e.rate > 0. { e.rate } else { 25. };
        (unit as f64 - e.origin) / fps
    };
    if s.secret {
        t.codec = Codec::Other("Encrypted audio".into());
        return Some(vec![t]);
    }
    if let Some(codec) = compression(e.about) {
        t.codec = codec;
        let mut base = 0;
        let (mut chunks, mut times) = (vec![], vec![]);
        for p in s.pieces.iter().filter(|p| p.pos + p.size <= end) {
            let one = !clipped(e, s);
            let time = if one { units(p.unit) } else { f64::NAN };
            let mut at = p.pos;
            while at < p.pos + p.size {
                let n = (p.pos + p.size - at).min(1 << 20);
                chunks.push((base, at, n as u32));
                times.push((if at == p.pos { time } else { f64::NAN }, p.broken));
                (at, base) = (at + n, base + n)
            }
        }
        t.joined = Some(Joined::Chunks(chunks));
        if t.codec.audio() {
            frames::sound(input, &mut t, &times, false)?
        }
        return Some(vec![t]);
    }
    t.bits = bits;
    let coding = label(e.about, 0x3d06);
    let (tag, big) = match coding {
        [4, 2, 2, 2, 3, 1, 1, _] => (6, false),
        [4, 2, 2, 1, 0x7e, ..] => (1, true),
        _ => (1, false),
    };
    let align = word(0x3d0a).filter(|n| *n > 0 && n.is_multiple_of(channels) && !digital);
    let size = align.map_or(bits.div_ceil(8), |n| n / channels).min(4);
    let size = if tag == 6 { 1 } else { size };
    let stored = if digital { 8 } else { channels };
    // Voices of a tape belong together in twos. Six are those of cinema.
    let pairs = digital || !matches!(channels, 1 | 2 | 6);
    let format = |first: usize| {
        if digital {
            pcm::Format::digital(rate, first)
        } else if pairs {
            pcm::Format::pair(rate, size * 8, tag, big, stored, first)
        } else {
            pcm::Format::new(rate, size * 8, tag, big, mix::wave_order(channels))
        }
    };
    let Some(first) = format(0) else {
        t.codec = Codec::Other("Unusual PCM".into());
        return Some(vec![t]);
    };
    let stride = first.stride as u64;
    t.pcm = Some(first);
    let clip = clipped(e, s) && !digital;
    // A length of about 40 ms, so that jumps are quick.
    let step = (rate as u64 / 25).max(1) * stride;
    let mut done = 0;
    for p in &s.pieces {
        let (mut at, stop) = (p.pos, (p.pos + p.size).min(end));
        if digital {
            at += 4
        }
        let mut time = units(p.unit);
        if clip {
            time = done as f64 / stride as f64 / rate as f64;
            done += p.size
        }
        let mut broken = p.broken;
        while at + stride <= stop {
            let n = if clip {
                (stop - at).min(step) / stride * stride
            } else {
                (stop - at) / stride * stride
            };
            if n > 1 << 26 || t.packets.len() > COUNT {
                break;
            }
            let mut q = Packet::new(at, n as usize, time);
            q.key = true;
            q.broken = std::mem::take(&mut broken);
            q.length = (n / stride) as f32 / rate as f32;
            time += (n / stride) as f64 / rate as f64;
            t.packets.push(q);
            at += n
        }
    }
    if !pairs || channels < 3 {
        return Some(vec![t]);
    }
    let list = (0..channels).step_by(2).filter_map(|i| {
        let mut t = t.clone();
        t.pcm = Some(format(i)?);
        t.channels = (channels - i).min(2);
        t.name = format!("Channels {} and {}", i + 1, i + 2);
        Some(t)
    });
    Some(list.collect())
}
/// Join tracks with one voice each to pairs, as recorders write them.
fn pair(tracks: Vec<Track>) -> Vec<Track> {
    let single = |t: &Track| t.codec == Codec::Pcm && t.channels == 1 && t.joined.is_none();
    let voices: Vec<usize> = (0..tracks.len()).filter(|&i| single(&tracks[i])).collect();
    let mut mates = HashMap::new();
    for v in voices.chunks_exact(2) {
        let [a, b] = [&tracks[v[0]], &tracks[v[1]]];
        let same = a.packets.len() == b.packets.len()
            && (a.rate, a.bits) == (b.rate, b.bits)
            && a.packets
                .iter()
                .zip(&b.packets)
                .all(|(a, b)| a.size == b.size);
        if same && !a.packets.is_empty() {
            mates.insert(v[0], v[1]);
        }
    }
    let gone: Vec<usize> = mates.values().copied().collect();
    let mut out = vec![];
    for (i, t) in tracks.iter().enumerate() {
        if gone.contains(&i) {
            continue;
        }
        let mut t = t.clone();
        if let Some(&k) = mates.get(&i) {
            let mut chunks = Vec::with_capacity(2 * t.packets.len());
            let mut base = 0;
            for (p, q) in t.packets.iter_mut().zip(&tracks[k].packets) {
                for at in [p.pos, q.pos] {
                    chunks.push((base, at, p.size));
                    base += p.size as u64
                }
                p.pos = base - 2 * p.size as u64;
                p.size *= 2
            }
            let place = voices.iter().position(|&v| v == i).unwrap_or(0);
            t.joined = Some(Joined::Chunks(chunks));
            t.pcm = t.pcm.map(pcm::Format::split);
            t.channels = 2;
            t.name = format!("Channels {} and {}", place + 1, place + 2)
        }
        out.push(t)
    }
    out
}
pub fn parse(input: &mut Input) -> Option<Layout> {
    let mut layout = Layout::new("MXF");
    let f = walk(input, &mut layout)?;
    if f.streams.is_empty() {
        return None;
    }
    let list = entries(&f);
    let mut tracks = vec![];
    for e in &list {
        index::active()?;
        let s = &f.streams[e.stream];
        let class = match e.about {
            Some(a) if a.get(0x3203).is_some() => 'v',
            Some(a) if a.get(0x3d03).is_some() => 'a',
            _ => s.class(),
        };
        layout.duration = layout.duration.max(e.duration);
        match class {
            'v' => tracks.extend(video(input, &mut layout, &f, e)),
            'a' => tracks.extend(sound(input, &f, e)?),
            _ => {
                let name = match label(e.about, 0x3004)[5] {
                    0x0d => "Data (VBI lines)",
                    0x0e => "Data (ancillary)",
                    _ => "Data",
                };
                tracks.push(Track::new(Codec::Other(name.into()), ""))
            }
        }
    }
    if list.iter().all(|e| e.duration == 0.) {
        layout.duration = f.seconds
    }
    layout.tracks = pair(tracks);
    describe(&mut layout, &f);
    if layout.damaged {
        layout.origin = Some(0.)
    }
    Some(layout)
}
/// What made the file, and its time code.
fn describe(layout: &mut Layout, f: &Found) {
    let makers = f.makers.first().into_iter().chain(f.makers.last());
    for (i, s) in makers.filter_map(|id| f.sets.get(id)).enumerate() {
        let list = [0x3c01, 0x3c02, 0x3c04].map(|tag| s.text(tag));
        let list: Vec<_> = list.iter().map(|s| s.trim()).collect();
        let name = if i == 0 {
            "Software"
        } else {
            "Modified with tool"
        };
        let text = list.join(" ");
        if !layout.tags.iter().any(|t| t.1 == text.trim()) {
            layout.tag(name, text.trim())
        }
    }
    let mut packages: Vec<_> = f.sets.iter().filter(|s| s.1.kind == 0x36).collect();
    packages.sort_by_key(|p| p.0);
    for (_, p) in packages {
        layout.tag("Clip name", p.text(0x4402));
        let find = |id: &[u8]| f.sets.get(id);
        let codes = p.list(0x4403).into_iter().filter_map(find);
        let codes = codes.filter_map(|t| t.get(0x4803).and_then(find));
        let mut codes = codes.flat_map(|s| s.list(0x1001)).filter_map(find);
        if let Some(c) = codes.find(|c| c.kind == 0x14)
            && let (Some(start), Some(base)) = (c.long(0x1501), c.word(0x1502))
        {
            let drop = c.word(0x1503) == Some(1);
            layout.tag("Time code", timecode(start.max(0) as u64, base, drop))
        }
    }
}
fn timecode(mut frame: u64, base: usize, drop: bool) -> String {
    let base = base.clamp(1, 1000) as u64;
    if drop && base.is_multiple_of(30) {
        // Two numbers are left out every minute except every tenth.
        let skip = base / 15;
        let (ten, one) = (base * 600 - 9 * skip, base * 60 - skip);
        let (tens, rest) = (frame / ten, frame % ten);
        let ones = rest.saturating_sub(skip) / one;
        frame += tens * 9 * skip + ones * skip
    }
    let second = frame / base;
    let mark = if drop { ';' } else { ':' };
    let (h, m, s, f) = (
        second / 3600 % 24,
        second / 60 % 60,
        second % 60,
        frame % base,
    );
    format!("{h:02}:{m:02}:{s:02}{mark}{f:02}")
}
#[test]
fn headers() {
    let mut b = [0u8; 32];
    b[..16].copy_from_slice(&[6, 14, 43, 52, 1, 2, 1, 1, 13, 1, 3, 1, 21, 1, 5, 1]);
    b[16] = 0x83;
    b[17..20].copy_from_slice(&[1, 2, 3]);
    assert_eq!(header(&b), Some((Kind::Essence, 20, 0x10203)));
    b[16] = 5;
    assert_eq!(header(&b), Some((Kind::Essence, 17, 5)));
    b[16] = 0x80;
    assert_eq!(header(&b), None);
    b[..13].copy_from_slice(&PARTITION);
    b[13] = 2;
    assert_eq!(start(&b), Some(0));
    assert_eq!(kind(&b[..16]), Some(Kind::Partition));
}
#[test]
fn time_codes() {
    assert_eq!(timecode(90000, 25, false), "01:00:00:00");
    assert_eq!(timecode(1799, 30, true), "00:00:59;29");
    assert_eq!(timecode(1800, 30, true), "00:01:00;02");
    assert_eq!(timecode(17982, 30, true), "00:10:00;00");
}
#[test]
fn counters_bridge_gaps() {
    let c = Clock {
        first: Some(0),
        counter: Some((9, 65530)),
        units: 10,
        ..Default::default()
    };
    assert_eq!(c.resume(1000, 3000, None), 30);
    assert_eq!(c.resume(1000, 3000, Some(12)), 27);
}
#[test]
fn intra_parameter_sets() {
    for (class, h) in [(50, 1080), (100, 1080), (50, 720), (100, 720)] {
        let sets = raw::sets(&Codec::Avc, &intra(class, h, true));
        assert_eq!(sets.len(), 2);
        assert_eq!((sets[0][0], sets[1][0]), (0x67, 0x68));
    }
}
