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

mod audio;
mod descriptors;
mod metadata;
mod video;
mod walk;
use audio::{pair, sound};
use descriptors::pictures;
#[cfg(test)]
use metadata::timecode;
use metadata::{describe, entries};
use video::video;
use walk::walk;
/// What all keys begin with.
const LABEL: [u8; 4] = [6, 0x0e, 0x2b, 0x34];
/// The beginning of a partition, except its kind.
const PARTITION: [u8; 13] = [6, 0x0e, 0x2b, 0x34, 2, 5, 1, 1, 0x0d, 1, 2, 1, 1];
const RUN_IN: usize = 1 << 16;
/// Most references of a list and most packages.
const LIST: usize = 1024;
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

    label_kind(k)
}
fn label_kind(k: &[u8]) -> Option<Kind> {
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
        (a > 0 && b > 0).then_some(a as f64 / b as f64)
    }
    fn text(&self, tag: u16) -> String {
        let words = self.get(tag).unwrap_or_default().as_chunks::<2>().0;
        let words = words.iter().map(|b| u16::from_be_bytes(*b));
        let words: Vec<_> = words.take_while(|&v| v != 0).take(1024).collect();
        String::from_utf16_lossy(&words)
    }
    /// The references in a list, as far as sensible.
    fn list(&self, tag: u16) -> Vec<&[u8]> {
        let b = self.get(tag).and_then(|b| b.get(8..)).unwrap_or_default();
        b.as_chunks::<16>()
            .0
            .iter()
            .take(LIST)
            .map(|b| &b[..])
            .collect()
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
    /// The package it stands in, later the number of its edit unit.
    unit: u64,
    /// Follows a gap.
    broken: bool,
}
/// All essence with one key in one container of the file.
struct Stream {
    container: usize,
    key: [u8; 16],
    secret: bool,
    pieces: Vec<Piece>,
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
    rate: f64,
    footer: u64,
    bodies: Vec<Body>,
}
/// A content package: what belongs to one edit unit of a container.
struct Package {
    pos: u64,
    /// Counter of its system item.
    count: Option<u16>,
    /// Its first element: zero for a system item, or one more than the stream.
    first: usize,
    /// Beginning of the gap in front.
    gap: Option<u64>,
}
/// The packages of one container.
#[derive(Default)]
struct Body {
    container: usize,
    packages: Vec<Package>,
    /// Streams of the last package.
    seen: Vec<usize>,
    /// Sum and number of the places of elements in whole packages.
    places: HashMap<usize, (u64, u64)>,
    gap: Option<u64>,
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
/// Eight bytes of a label from the ninth on tell what it means.
fn label(s: Option<&Set>, tag: u16) -> [u8; 8] {
    let b = s.and_then(|s| s.get(tag)).filter(|b| b.len() == 16);
    b.map_or([0; 8], |b| b[8..].try_into().unwrap())
}
/// Whether a picture of AVC brings its parameters.
pub fn equipped(b: &[u8]) -> bool {
    b.windows(4).any(|w| w[..3] == [0, 0, 1] && w[3] & 31 == 7)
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
        out.extend([0, 0, 1]);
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
    // Some writers name the wrong kind.
    if s.pieces.len() == 1 && e.duration * e.rate > 1.5 {
        return true;
    }
    match wrap {
        1 | 2 if c[..4] == [0x0d, 1, 3, 1] => wrap == 2,
        _ => s.pieces.len() == 1 || (s.pieces.len() as f64) < e.duration * e.rate * 0.7,
    }
}

fn stream_class(e: &Entry, s: &Stream) -> char {
    match e.about {
        Some(a) if a.get(0x3203).is_some() => 'v',
        Some(a) if a.get(0x3d03).is_some() => 'a',
        _ => s.class(),
    }
}
fn data_track(e: &Entry) -> Track {
    let name = match label(e.about, 0x3004)[5] {
        0x0d => "Data (VBI lines)",
        0x0e => "Data (ancillary)",
        _ => "Data",
    };

    Track::new(Codec::Other(name.into()), "")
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
        layout.duration = layout.duration.max(e.duration);
        match stream_class(e, s) {
            'v' => tracks.extend(video(input, &mut layout, &f, e)),
            'a' => tracks.extend(sound(input, &f, e)?),

            _ => tracks.push(data_track(e)),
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
#[cfg(test)]
mod tests;
