// A map of the parts of a file that hold media data, whatever its name or
// its first bytes say. Damaged files can hold hours of zeros, noise or
// pieces of deleted files in front of, between and after them.
use crate::{
    be, containers,
    demux::{Codec, Input, frames, number},
    index,
};
use std::{collections::BTreeMap, ops::Range, path::Path, sync::atomic::Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Shape {
    /// MPEG transport stream with this packet size.
    Transport(usize),
    Program,
    Matroska,
    Avi,
    Flash,
    Ogg,
    /// Units of H.264 and H.265 with their length in front.
    Avc,
    Hevc,
    /// Units behind start codes.
    AvcStream,
    HevcStream,
    MpegStream,
    ProRes,
    Jpeg,
    /// Sound that marks each of its packets.
    Aac,
    Mpa,
    Dolby,
}
impl Shape {
    /// Kinds that hold others.
    pub fn container(self) -> bool {
        self <= Self::Ogg
    }
    /// Pictures between start codes and nothing else.
    pub fn stream(self) -> bool {
        matches!(self, Self::AvcStream | Self::HevcStream | Self::MpegStream)
    }
    /// Kinds that MP4 and MOV files consist of.
    pub fn boxed(self) -> bool {
        matches!(self, Self::Avc | Self::Hevc | Self::ProRes | Self::Jpeg)
    }
    /// Bytes that may lie between two pieces of one stretch, and how many
    /// pieces a stretch needs to be more than chance.
    fn chain(self) -> (u64, u32) {
        match self {
            Self::Avc | Self::Hevc => (1 << 20, 5),
            Self::AvcStream | Self::HevcStream | Self::MpegStream => (1 << 20, 6),
            Self::Jpeg | Self::ProRes => (2 << 20, 2),
            Self::Transport(_) => (1 << 16, 8),
            _ => (1 << 16, 3),
        }
    }
}
/// A piece with a recognised structure and how many times it was confirmed.
#[derive(Clone, Debug)]
struct Hit {
    range: Range<u64>,
    shape: Shape,
    weight: u32,
}
#[derive(Clone, Debug)]
pub struct Island {
    pub range: Range<u64>,
    pub shape: Shape,
    /// Bytes with a recognised structure.
    pub covered: u64,
    /// The pieces themselves in the order of the file.
    pub pieces: Vec<Range<u64>>,
}
#[derive(Default)]
pub struct Map {
    pub islands: Vec<Island>,
    /// Descriptions that survived: indexes of MP4 files, settings of pictures
    /// apart from them, and the headers of AVI, Matroska and FLV files.
    pub indexes: Vec<u64>,
    pub records: Vec<(Codec, Vec<u8>)>,
    pub heads: Vec<(Shape, u64)>,
    /// What encoders say about their settings.
    pub notes: Vec<String>,
    pub len: u64,
    /// Bytes that are zero.
    pub blank: u64,
}
/// Bytes that every test may look ahead.
const AHEAD: usize = 2048;
const BLOCK: usize = 1 << 18;
const PART: u64 = 32 << 20;

/// Values with which some structure can begin.
static FIRST: [bool; 256] = {
    let mut t = [false; 256];
    let list = b"\0Gahimx\x08\x09\x12\x1f\xa3RLOF\xff\x0b0123456789\x1a\x16";
    let mut i = 0;
    while i < list.len() {
        t[list[i] as usize] = true;
        i += 1
    }
    t
};
fn frame(shape: Shape, b: &[u8]) -> Option<usize> {
    let codec = match shape {
        Shape::Aac => Codec::Aac,
        Shape::Mpa => Codec::Mpa,
        _ => Codec::Dolby,
    };
    Some(frames::sync(&codec, &mut None, b)?.1).filter(|&n| n > 16)
}
/// The kind of a unit behind a start code.
fn coded(b: &[u8]) -> Option<Shape> {
    let (a, c) = (*b.first()?, *b.get(1)?);
    if matches!(a, 0x65 | 0x61 | 0x41 | 0x21 | 0x01 | 0x25 | 0x45) && c & 128 != 0
        || matches!(a, 0x67 | 0x27) && matches!(c, 66 | 77 | 88 | 100 | 110 | 122 | 244)
        || matches!(a, 0x68 | 0x28) && c & 128 != 0
        || a == 9 && c & 31 == 16
    {
        return Some(Shape::AvcStream);
    }
    if a & 129 == 0 && c == 1 && matches!(a >> 1, 0..=9 | 16..=21 | 32..=35 | 39) {
        return Some(Shape::HevcStream);
    }
    let slice = (1..=0xaf).contains(&a) && c >> 3 != 0;
    (slice || matches!(a, 0xb3 | 0xb8) || a == 0xb5 && matches!(c >> 4, 1 | 2 | 8))
        .then_some(Shape::MpegStream)
}
/// Length of the pack or packet of a program stream.
fn pack(b: &[u8]) -> Option<usize> {
    if b.get(..3)? != [0, 0, 1] {
        return None;
    }
    match *b.get(3)? {
        0xba if b.get(4)? >> 6 == 1 => Some(14 + (b.get(13)? & 7) as usize),
        0xba if b[4] >> 4 == 2 => Some(12),
        0xb9 => Some(4),
        0xbb..=0xff => Some(6 + number(b.get(4..6)?) as usize).filter(|&n| n > 6),
        _ => None,
    }
}
/// Length of an element of a cluster. Others end the walk.
fn element(b: &[u8]) -> Option<u64> {
    let mut s = b;
    let id = containers::vint(&mut s, true)?;
    let n = containers::vint(&mut s, false)? as u64;
    let head = (b.len() - s.len()) as u64;
    let fine = match id {
        0xa3 => {
            let track = s.first()?;
            track & 128 != 0 && track & 127 != 0 && s.get(3)? & 0x70 == 0 && n > 4
        }
        0xa0 => s.starts_with(&[0xa1]) || s.starts_with(&[0x9b]) || s.starts_with(&[0xfb]),
        0xe7 => (1..=8).contains(&n),
        0xa7 | 0xab => (1..=8).contains(&n),
        0xbf => n == 4,
        0xec => true,
        _ => false,
    };
    (fine && n < 1 << 26).then_some(head + n)
}
fn cluster(b: &[u8]) -> Option<usize> {
    if !b.starts_with(&[0x1f, 0x43, 0xb6, 0x75]) {
        return None;
    }
    let mut s = &b[4..];
    containers::vint(&mut s, false)?;
    element(s)?;
    Some(b.len() - s.len())
}
/// Length of a chunk of AVI data.
fn chunk(b: &[u8]) -> Option<u64> {
    let digits = b.get(..2)?.iter().all(u8::is_ascii_digit) && b[0] < b'2';
    let kind = b.get(2..4)?;
    let known = digits && matches!(kind, b"dc" | b"db" | b"wb" | b"pc" | b"tx")
        || b.starts_with(b"ix0") && b[3].is_ascii_digit()
        || b.starts_with(b"JUNK");
    if b.starts_with(b"LIST") && b.get(8..12)? == b"rec " {
        return Some(12);
    }
    let n = u32::from_le_bytes(b.get(4..8)?.try_into().ok()?) as u64;
    (known && n < 1 << 26).then_some(8 + n.next_multiple_of(2))
}
/// Length of a tag of FLV data with the size behind it.
fn tag(b: &[u8]) -> Option<u64> {
    let known = matches!(*b.first()?, 8 | 9 | 18) && b.get(8..11)? == [0; 3];
    let n = number(b.get(1..4)?);
    (known && n > 1).then_some(11 + n + 4)
}
fn page(b: &[u8]) -> Option<usize> {
    if !b.starts_with(b"OggS\0") || b.get(5)? > &7 {
        return None;
    }
    let count = *b.get(26)? as usize;
    let sizes = b.get(27..27 + count)?;
    Some(27 + count + sizes.iter().map(|&v| v as usize).sum::<usize>())
}
struct Scanner {
    /// One for reading in sequence, one for following what was found.
    walk: Input,
    hits: Vec<Hit>,
    map: Map,
    /// Where the part ends that this thread works on.
    stop: u64,
}
impl Scanner {
    fn hit(&mut self, from: u64, end: u64, shape: Shape, weight: u32) {
        // Neighbours of one kind are one piece.
        if let Some(h) = self.hits.last_mut()
            && h.shape == shape
            && h.range.end == from
        {
            h.range.end = end;
            h.weight += weight;
            return;
        }
        self.hits.push(Hit {
            range: from..end,
            shape,
            weight,
        })
    }
    /// Follow pieces that tell their own length. Returns the end of the last
    /// one whose successor makes sense, or the end of the file.
    fn follow(&mut self, from: u64, size: impl Fn(&[u8]) -> Option<u64>) -> (u64, u32) {
        let mut pos = from;
        let mut count = 0;
        let mut last = from;
        while let Some(n) = size(self.walk.peek(pos, 1200)) {
            last = pos;
            if pos + n > self.walk.len {
                return (pos, count);
            }
            pos += n;
            count += 1;
            if pos >= self.stop && count > 8 || count % 256 == 0 && index::active().is_none() {
                return (pos, count);
            }
        }
        // The length of the last one may be damaged.
        if pos == self.walk.len || count < 2 {
            (pos, count)
        } else {
            (last, count - 1)
        }
    }
    /// Look at one place. Returns where to go on if something was found.
    fn test(&mut self, b: &[u8], pos: u64) -> Option<u64> {
        let chain = |s: &mut Self, from: u64, shape, size: &dyn Fn(&[u8]) -> Option<u64>| {
            let (end, n) = s.follow(from, size);
            if n < 3 {
                return None;
            }
            s.hit(from, end, shape, n);
            Some(end)
        };
        match b[0] {
            b'G' => {
                let step = [188, 192, 204].into_iter().find(|&step| {
                    (1..5).all(|k| b.get(k * step) == Some(&b'G'))
                        && b[1] & 128 == 0
                        && b[3] & 0x30 != 0
                })?;
                let size =
                    |b: &[u8]| (b.first() == Some(&b'G') && b[1] & 128 == 0).then_some(step as u64);
                // The packets of recorders have a time in front.
                let early = if step == 192 { pos.min(4) } else { 0 };
                let (end, n) = self.follow(pos, size);
                self.hit(pos - early, end - early, Shape::Transport(step), n);
                Some(end)
            }
            0 if b[1] == 0 && b[2] == 1 => {
                if pack(b).is_some() && b[3] != 0xb9 {
                    let size = |b: &[u8]| pack(b).map(|n| n as u64);
                    return chain(self, pos, Shape::Program, &size);
                }
                let shape = coded(&b[3..])?;
                // Fits a length of 256 to 511 as well.
                let codec = Codec::Avc;
                if frames::plausible(&codec, b) && self.unit(b, pos).is_some() {
                    return Some(pos + 4 + number(&b[..4]));
                }
                self.hit(pos, pos + 4, shape, 1);
                None
            }
            0 => self.unit(b, pos),
            8 | 9 | 18 => {
                let n = tag(b)?;
                let size = |b: &[u8]| tag(b);
                let back = number(self.walk.get(pos + n - 4, 4)?);
                if back != n - 4 {
                    return None;
                }
                let (end, n) = self.follow(pos, size);
                self.hit(pos, end, Shape::Flash, n + 2);
                Some(end)
            }
            0x1f => {
                let head = cluster(b)? as u64;
                let (end, n) = self.follow(pos + head, element);
                self.hit(pos, end.max(pos + head), Shape::Matroska, n + 2);
                Some(end.max(pos + head))
            }
            0xa3 => {
                element(b)?;
                chain(self, pos, Shape::Matroska, &element)
            }
            0x1a if b.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) => {
                self.map.heads.push((Shape::Matroska, pos));
                None
            }
            0x16 if b.starts_with(&[0x16, 0x54, 0xae, 0x6b]) => {
                self.map.heads.push((Shape::Matroska, pos));
                None
            }
            b'0' | b'1' => {
                chunk(b)?;
                chain(self, pos, Shape::Avi, &chunk)
            }
            b'L' if b.starts_with(b"LIST") && b[8..12] == *b"hdrl" => {
                self.map.heads.push((Shape::Avi, pos));
                None
            }
            b'F' if b.starts_with(b"FLV\x01") => {
                self.map.heads.push((Shape::Flash, pos));
                None
            }
            b'O' => {
                page(b)?;
                chain(self, pos, Shape::Ogg, &|b| page(b).map(|n| n as u64))
            }
            b'm' if pos >= 4 && b.starts_with(b"moov") => {
                let head = self.walk.peek(pos - 4, 16).to_vec();
                if be(&head, 0)? > 16 && matches!(&head[12..16], b"mvhd" | b"cmov" | b"trak") {
                    self.map.indexes.push(pos - 4)
                }
                None
            }
            b'a' if b.starts_with(b"avcC\x01") => self.record(Codec::Avc, pos),
            b'h' if b.starts_with(b"hvcC\x01") => self.record(Codec::Hevc, pos),
            b'x' if b.starts_with(b"x264 - core ") || b.starts_with(b"x265 (build ") => {
                let text = b.iter().take_while(|v| (32..127).contains(*v));
                let text: String = text.map(|&v| v as char).collect();
                if self.map.notes.len() < 64 && !self.map.notes.contains(&text) {
                    self.map.notes.push(text)
                }
                None
            }
            b'i' if pos >= 4 && b.starts_with(b"icpf") => {
                let n = number(self.walk.get(pos - 4, 4)?);
                if !(64..1 << 26).contains(&n) {
                    return None;
                }
                self.hit(pos - 4, pos - 4 + n, Shape::ProRes, 1);
                Some(pos - 4 + n)
            }
            0xff if b[1] == 0xd8 && b[2] == 0xff => {
                let limit = self.walk.len.min(pos + (1 << 25));
                let end = super::parts::picture(&mut self.walk, pos, limit)?;
                if end - pos < 200 {
                    return None;
                }
                self.hit(pos, end, Shape::Jpeg, 1);
                Some(end)
            }
            0xff | 0x0b => {
                let list = if b[0] == 0x0b {
                    &[Shape::Dolby][..]
                } else {
                    &[Shape::Aac, Shape::Mpa]
                };
                for &shape in list {
                    let Some(n) = frame(shape, b) else { continue };
                    // Look ahead inside the block before reading elsewhere.
                    if b.get(n..n + 8).is_some_and(|b| frame(shape, b).is_none()) {
                        continue;
                    }
                    let size = |b: &[u8]| frame(shape, b).map(|n| n as u64);
                    let (end, n) = self.follow(pos, size);
                    if n >= 5 {
                        self.hit(pos, end, shape, n);
                        return Some(end);
                    }
                }
                None
            }
            _ => None,
        }
    }
    /// Units with their length in front, alone or in a row.
    fn unit(&mut self, b: &[u8], pos: u64) -> Option<u64> {
        // Some units make sense as either kind.
        let mut last = None;
        for (codec, shape) in [(Codec::Avc, Shape::Avc), (Codec::Hevc, Shape::Hevc)] {
            if !frames::plausible(&codec, b) {
                continue;
            }
            let size = |b: &[u8]| frames::plausible(&codec, b).then(|| 4 + number(&b[..4]));
            let next = pos + 4 + number(&b[..4]);
            let row = match b.get((next - pos) as usize..) {
                Some(b) if b.len() >= 6 => size(b).is_some(),
                _ => size(self.walk.peek(next, 16)).is_some(),
            };
            if row {
                let (end, n) = self.follow(pos, size);
                // Three in a row are certain, others need company.
                if n >= 2 {
                    self.hit(pos, end, shape, 2 * n);
                    last = last.max(Some(end));
                    continue;
                }
            }
            let mut head = b[..b.len().min(256)].to_vec();
            if row {
                // With the start of another unit behind it any size will do.
                head[..4].copy_from_slice(&[0, 0, 16, 0])
            }
            let picture = frames::slice(&codec, &head);
            if picture && next <= self.walk.len {
                self.hit(pos, next, shape, 1)
            }
        }
        last
    }
    fn record(&mut self, codec: Codec, pos: u64) -> Option<u64> {
        let n = be(self.walk.get(pos.checked_sub(4)?, 4)?, 0)?;
        if (16..1 << 14).contains(&n) && self.map.records.len() < 256 {
            let data = self.walk.get(pos + 4, n - 8)?.to_vec();
            self.map.records.push((codec, data))
        }
        None
    }
}
fn blank(b: &[u8]) -> bool {
    let (words, rest) = b.as_chunks::<64>();
    words.iter().all(|w| w.iter().fold(0, |a, &v| a | v) == 0) && rest.iter().all(|&v| v == 0)
}
/// Scan the file at `path`. `report` hears of the bytes that are done.
pub fn scan(path: &Path, report: &(dyn Fn(u64, u64) + Sync)) -> Option<Map> {
    let len = std::fs::metadata(path).ok()?.len();
    let open = || super::open(path).ok();
    let count = len.div_ceil(PART) as usize;
    let done = std::sync::atomic::AtomicU64::new(0);
    let work = |state: &mut (Option<Input>, Option<Input>), i: usize| {
        let (Some(input), Some(walk)) = (&mut state.0, state.1.take().or_else(open)) else {
            return (vec![], Map::default());
        };
        let start = i as u64 * PART;
        let stop = (start + PART).min(len);
        let mut s = Scanner {
            walk,
            hits: vec![],
            map: Map::default(),
            stop,
        };
        let mut pos = start;
        while pos < stop && index::active().is_some() {
            let b = input.peek(pos, BLOCK + AHEAD);
            if b.is_empty() {
                break;
            }
            let last = b.len() < BLOCK + AHEAD;
            let n = (b.len() - if last { 0 } else { AHEAD }).min((stop - pos) as usize);
            let mut i = 0;
            let mut jump = None;
            while i < n {
                if i % 4096 == 0 && blank(&b[i..(i + 4096).min(n)]) {
                    let k = 4096.min(n - i);
                    s.map.blank += k as u64;
                    i += k;
                    continue;
                }
                let edge = (i + 1).next_multiple_of(4096).min(n);
                let Some(k) = b[i..edge].iter().position(|&v| FIRST[v as usize]) else {
                    i = edge;
                    continue;
                };
                i += k;
                let rest = &b[i..];
                if rest.len() < 32 {
                    i += 1;
                    continue;
                }
                match s.test(&rest[..rest.len().min(AHEAD)], pos + i as u64) {
                    Some(to) if to >= pos + n as u64 => {
                        jump = Some(to);
                        break;
                    }
                    Some(to) if to > pos + i as u64 => i = (to - pos) as usize,
                    _ => i += 1,
                }
            }
            let next = jump.unwrap_or(pos + n as u64);
            let step = next.min(stop) - pos;
            let all = done.fetch_add(step, Ordering::Relaxed) + step;
            report(all, len);
            pos = next
        }
        state.1 = Some(s.walk);
        (s.hits, s.map)
    };
    let threads = index::threads().min(4);
    let lists = index::share(count, threads, || (open(), open()), work)?;
    let mut map = Map {
        len,
        ..Map::default()
    };
    let mut hits = vec![];
    for (list, m) in lists {
        hits.extend(list);
        map.indexes.extend(m.indexes);
        map.records.extend(m.records);
        map.heads.extend(m.heads);
        for note in m.notes {
            if !map.notes.contains(&note) {
                map.notes.push(note)
            }
        }
        map.blank += m.blank
    }
    map.islands = join(hits);
    Some(map)
}
/// Join pieces that belong together and forget those that stand alone.
fn join(hits: Vec<Hit>) -> Vec<Island> {
    let mut out: Vec<Island> = vec![];
    let mut shapes: Vec<Shape> = hits.iter().map(|h| h.shape).collect();
    shapes.sort();
    shapes.dedup();
    for shape in shapes {
        let list: Vec<&Hit> = hits.iter().filter(|h| h.shape == shape).collect();
        chains(shape, &list, &mut out)
    }
    for i in &mut out {
        i.covered = i.covered.min(i.range.end - i.range.start)
    }
    out.sort_by_key(|i| i.range.start);
    out
}
/// Pieces that look right by chance lie among those that are. Follow the
/// chains with the greatest weight.
fn chains(shape: Shape, list: &[&Hit], out: &mut Vec<Island>) {
    let (gap, need) = shape.chain();
    let units = matches!(shape, Shape::Avc | Shape::Hevc);
    // Pieces by their ends, and the weight up to each and the one before it.
    let mut ends: BTreeMap<(u64, usize), ()> = BTreeMap::new();
    let mut best: Vec<(u32, Option<usize>)> = vec![];
    for (k, h) in list.iter().enumerate() {
        let start = h.range.start;
        let from = start.saturating_sub(gap);
        let near = ends.range((from, 0)..(start + 4096, 0)).rev().take(256);
        let fits = near.map(|(e, _)| e.1).filter(|&i| {
            let end = list[i].range.end;
            // Single units occur by chance at random distances.
            let alone = units && list[i].weight < 2 && h.weight < 2;
            !alone || end <= start && start - end < gap / 64
        });
        // Chance makes long ones.
        let long = |i: usize| list[i].range.end - list[i].range.start;
        let before = fits.max_by_key(|&i| (best[i].0, std::cmp::Reverse(long(i))));
        best.push((h.weight + before.map_or(0, |i| best[i].0), before));
        ends.insert((h.range.end, k), ());
    }
    let mut order: Vec<usize> = (0..list.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(best[i].0));
    let mut used = vec![false; list.len()];
    let mut found: Vec<(Island, u32)> = vec![];
    for i in order {
        let mut next = (!used[i]).then_some(i);
        let mut island = Island {
            range: list[i].range.clone(),
            shape,
            covered: 0,
            pieces: vec![],
        };
        let mut weight = 0;
        while let Some(i) = next.filter(|&i| !used[i]) {
            used[i] = true;
            let h = list[i];
            island.range.start = island.range.start.min(h.range.start);
            island.range.end = island.range.end.max(h.range.end);
            island.covered += h.range.end - h.range.start;
            weight += h.weight;
            island.pieces.push(h.range.clone());
            next = best[i].1
        }
        island.pieces.reverse();
        if weight >= need {
            found.push((island, weight))
        }
    }
    found.sort_by_key(|f| f.0.range.start);
    let mut open: Option<(Island, u32)> = None;
    for (island, weight) in found {
        match &mut open {
            // Overlapping chains cannot both be right.
            Some((o, w)) if island.range.start < o.range.end.saturating_sub(gap / 4) => {
                if weight > *w {
                    open = Some((island, weight))
                }
            }
            // Pieces cut at the borders between threads.
            Some((o, w)) if island.range.start <= o.range.end + gap => {
                o.range.end = o.range.end.max(island.range.end);
                o.covered += island.covered;
                o.pieces.extend(island.pieces);
                *w += weight
            }
            _ => {
                out.extend(open.take().map(|o| o.0));
                open = Some((island, weight))
            }
        }
    }
    out.extend(open.map(|o| o.0))
}
#[test]
fn chance_does_not_break_a_chain() {
    let hit = |start: u64, end: u64, weight| Hit {
        range: start..end,
        shape: Shape::Avc,
        weight,
    };
    // One long piece by chance begins before the others and ends among them.
    let mut list = vec![hit(1000, 400_000, 1), hit(50_000_000, 50_100_000, 1)];
    list.extend((0..20).map(|i| hit(200_000 + i * 20_000, 219_000 + i * 20_000, 1)));
    list.sort_by_key(|h| h.range.start);
    let found = join(list);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].range, 200_000..599_000);
    assert_eq!(found[0].pieces.len(), 20);
}
