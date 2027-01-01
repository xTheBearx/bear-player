// A few pictures of a stretch, on which settings are tried.
use super::clips::Viewer;
use crate::{
    bits::Bits,
    demux::{Codec, Input, Track, frames, number},
    index,
};
use std::ops::Range;
/// A unit without its length, and its place in the file.
pub struct Unit {
    pub data: Vec<u8>,
}
#[derive(Default)]
pub struct Sample {
    /// Slices in the order of the file.
    pub units: Vec<Unit>,
    /// Parameter sets among them.
    pub sets: Vec<Vec<u8>>,
    /// What the encoder wrote about itself.
    pub notes: Vec<String>,
    /// HEVC prefix SEI that may describe HDR colour or luminance.
    pub hdr: Vec<Vec<u8>>,
    /// Suffix SEI directly following a key slice and its index in units.
    pub checks: Vec<(usize, Vec<u8>)>,
    /// Pieces between the units, where sound may be.
    pub between: Vec<Range<u64>>,
}
/// What kind of unit this is, for both codecs.
#[derive(PartialEq, Clone, Copy)]
pub enum Role {
    /// A slice of a picture that needs no other.
    Key,
    Slice,
    Set,
    Other,
}
pub fn role(codec: &Codec, b: &[u8]) -> Role {
    let Some(&first) = b.first() else {
        return Role::Other;
    };
    if *codec == Codec::Avc {
        match first & 31 {
            5 => Role::Key,
            1 => Role::Slice,
            7 | 8 | 13 => Role::Set,
            _ => Role::Other,
        }
    } else {
        match first >> 1 & 63 {
            _ if b.get(1).is_some_and(|v| v >> 3 > 0) => Role::Other,
            16..=21 => Role::Key,
            0..=9 => Role::Slice,
            32..=34 => Role::Set,
            _ => Role::Other,
        }
    }
}
/// Number of the picture parameter set of a slice, or of the set itself.
pub(super) fn owner(codec: &Codec, b: &[u8]) -> Option<u32> {
    let mut data = vec![];
    super::plain(b.get(..b.len().min(24))?, &mut data);
    let mut r = Bits::new(&data);
    if *codec == Codec::Avc {
        match r.get(8)? & 31 {
            1 | 5 => {
                r.ue()?;
                r.ue()?;
            }
            8 => (),
            _ => return None,
        }
    } else {
        let head = r.get(16)?;
        let kind = head >> 9;
        if head >> 3 & 63 > 0 {
            return None;
        }
        match kind {
            0..=9 => r.skip(1)?,
            16..=21 => r.skip(2)?,
            34 => (),
            _ => return None,
        }
    }
    Some(r.ue()? as u32)
}
/// Size of the pictures if this unit is a sequence parameter set.
pub fn area(codec: &Codec, b: &[u8]) -> Option<[usize; 2]> {
    let first = *b.first()?;
    if *codec == Codec::Mpeg {
        let size = number(b.get(1..4).filter(|_| first == 0xb3)?) as usize;
        return Some([size >> 12, size & 4095]);
    }
    if *codec == Codec::Avc {
        return (first & 31 == 7).then(|| crate::avc::probe::area(b))?;
    }
    let mut data = vec![];
    (first >> 1 == 33).then(|| {
        super::plain(b, &mut data);
        crate::hevc::probe::area(&data)
    })?
}
/// Size of a key picture of codecs that have it in every one.
pub fn size(codec: &Codec, b: &[u8]) -> Option<[usize; 2]> {
    match codec {
        Codec::Vp8 => {
            let size = b.get(6..10).filter(|_| b[3..6] == [0x9d, 1, 0x2a])?;
            let half = |i: usize| u16::from_le_bytes([size[i], size[i + 1]]) as usize & 0x3fff;
            Some([half(0), half(2)])
        }
        Codec::Vp9 => vp9_size(b),
        Codec::Av1 => crate::av1::size(b),
        Codec::Jpeg => jpeg_size(b),
        _ => None,
    }
}
fn vp9_size(b: &[u8]) -> Option<[usize; 2]> {
    let mut r = Bits::new(b);
    r.skip(2)?;
    let profile = r.get(1)? + 2 * r.get(1)?;
    r.skip(if profile == 3 { 1 } else { 0 })?;
    // Not a repeated picture, but a key picture.
    if r.get(2)? != 0 || r.get(26)? & 0xffffff != 0x498342 {
        return None;
    }
    r.skip(if profile > 1 { 1 } else { 0 })?;
    let plain = r.get(3)? != 7;
    r.skip(match (plain, profile & 1) {
        (true, n) => 1 + 3 * n,
        (false, n) => n,
    })?;
    Some([r.get(16)? + 1, r.get(16)? + 1])
}

fn jpeg_size(b: &[u8]) -> Option<[usize; 2]> {
    let mut at = 2;
    loop {
        let head = b.get(at..at + 9).filter(|h| h[0] == 255)?;
        let half = |i: usize| number(&head[i..i + 2]) as usize;
        match head[1] {
            0xc4 | 0xcc => (),
            0xc0..=0xcf => return Some([half(7), half(5)]),
            0xda => return None,
            _ => (),
        }
        at += 2 + half(2)
    }
}
/// Whether a slice is the first of its picture.
pub fn leads(codec: &Codec, b: &[u8]) -> bool {
    let at = if *codec == Codec::Avc { 1 } else { 2 };
    b.get(at).is_some_and(|v| v & 128 != 0)
}
/// A short unit that only occurs behind a picture.
pub(super) fn trailer(codec: &Codec, b: &[u8]) -> bool {
    let [0, 0, 0, _, unit, 1, ..] = b else {
        return false;
    };
    *codec == Codec::Hevc && matches!(unit >> 1, 36 | 37 | 40)
}
/// The options that x264 and x265 leave in a unit of their own.
fn note(data: &[u8]) -> Option<String> {
    let find = |name: &[u8]| data.windows(name.len()).position(|w| w == name);
    let at = find(b"x264 - core ").or_else(|| find(b"x265 (build "))?;
    let text = data[at..].iter().take_while(|v| (32..127).contains(*v));
    Some(text.map(|&v| v as char).take(4096).collect())
}
struct Scan {
    pos: u64,
    room: usize,
    keys: usize,
}

impl Scan {
    fn next(
        &self,
        codec: &Codec,
        head: &[u8],
        edge: &Range<u64>,
        last: Option<u8>,
    ) -> Option<usize> {
        if !frames::plausible(codec, head) {
            return None;
        }
        let n = number(&head[..4]) as usize;
        let end = self.pos.checked_add(4 + n as u64)?;
        // Further slices of a picture are of the same kind.
        let known = last == Some(head[4]) || frames::slice(codec, head) || trailer(codec, head);
        (end <= edge.end && (end <= edge.start || known)).then_some(n)
    }
}

impl Sample {
    /// A sample from units that were found in another way.
    pub fn of(codec: &Codec, units: impl Iterator<Item = Vec<u8>>) -> Self {
        let mut s = Self::default();
        let mut key = false;
        for data in units.take(1200) {
            let kind = role(codec, &data);
            s.prefix(codec, &data);
            if key {
                s.suffix(codec, &data);
            }
            key = kind == Role::Key;
            match kind {
                Role::Set if !s.sets.contains(&data) => s.sets.push(data),
                Role::Key | Role::Slice => s.units.push(Unit { data }),
                _ if s.notes.is_empty() => s.notes.extend(note(&data)),
                _ => (),
            }
        }
        s
    }
    /// Read units from the pieces of a stretch until there are plenty.
    pub fn read(input: &mut Input, codec: &Codec, pieces: &[Range<u64>]) -> Option<Self> {
        let mut s = Self::default();
        let mut scan = Scan {
            pos: pieces.first()?.start,
            room: 48usize << 20,
            keys: 0,
        };
        for (i, piece) in pieces.iter().enumerate() {
            index::active()?;
            if piece.start > scan.pos && piece.start - scan.pos < 1 << 21 {
                s.between.push(scan.pos..piece.start)
            }
            scan.pos = scan.pos.max(piece.start);
            // The last unit of a row is not part of the piece.
            let next = pieces.get(i + 1).map_or(input.len, |p| p.start);
            let more = s.walk(input, codec, piece.end..next, &mut scan);
            if !more || s.units.len() > 1200 {
                break;
            }
        }
        Some(s)
    }
    /// Read the units of a piece and the one behind it, which ends before the
    /// next piece. `edge` has the places of both. Returns whether there is
    /// room for more.
    fn walk(
        &mut self,
        input: &mut Input,
        codec: &Codec,
        edge: Range<u64>,
        scan: &mut Scan,
    ) -> bool {
        let mut last = None;
        while scan.pos <= edge.start {
            let head = input.peek(scan.pos, 16);
            let Some(n) = scan.next(codec, head, &edge, last) else {
                break;
            };
            let kind = role(codec, &head[4..]);
            if scan.keys > 3 && kind == Role::Key && self.units.len() > 100 || n > scan.room {
                return false;
            }
            let first = head[4];
            let Some(data) = input.get(scan.pos + 4, n) else {
                return false;
            };
            if last.is_some_and(|v| matches!(v >> 1, 16..=21)) {
                self.suffix(codec, data);
            }
            last = Some(first);
            self.record(codec, data, kind, (&mut scan.room, &mut scan.keys));
            scan.pos += 4 + n as u64;
        }
        true
    }
    fn prefix(&mut self, codec: &Codec, data: &[u8]) {
        if *codec == Codec::Hevc
            && data.first() == Some(&78)
            && data.len() <= 4096
            && self.hdr.len() < 8
        {
            self.hdr.push(data.to_vec());
        }
    }

    fn suffix(&mut self, codec: &Codec, data: &[u8]) {
        if *codec != Codec::Hevc || data.first() != Some(&80) {
            return;
        }
        let Some(u) = self.units.last() else { return };
        if self.checks.len() < 4
            && data.len() <= 4096
            && role(codec, &u.data) == Role::Key
            && leads(codec, &u.data)
        {
            self.checks.push((self.units.len() - 1, data.to_vec()));
        }
    }

    fn record(
        &mut self,
        codec: &Codec,
        data: &[u8],
        kind: Role,
        (room, keys): (&mut usize, &mut usize),
    ) {
        self.prefix(codec, data);
        match kind {
            Role::Set if self.sets.len() < 64 => {
                if !self.sets.iter().any(|v| v == data) {
                    self.sets.push(data.to_vec());
                }
            }
            Role::Key | Role::Slice => {
                *room -= data.len();
                *keys += (kind == Role::Key && leads(codec, data)) as usize;
                self.units.push(Unit {
                    data: data.to_vec(),
                });
            }
            _ if self.notes.is_empty() => self.notes.extend(note(data)),
            _ => (),
        }
    }
    /// Pictures from the first key picture on, with the lengths in front.
    pub fn pictures(&self, codec: &Codec, count: usize) -> Vec<Vec<u8>> {
        let key = |u: &Unit| role(codec, &u.data) == Role::Key && leads(codec, &u.data);
        let first = self.units.iter().position(key);
        // Some streams refresh gradually or mark intra pictures otherwise.
        let first = first.unwrap_or(0);
        let mut out: Vec<Vec<u8>> = vec![];
        for u in self.units.iter().skip(first) {
            if leads(codec, &u.data) {
                if out.len() == count {
                    break;
                }
                out.push(vec![])
            }
            let Some(p) = out.last_mut() else { continue };
            p.extend((u.data.len() as u32).to_be_bytes());
            p.extend(&u.data)
        }
        out
    }
    /// The most pictures in a row that these settings decode without a fault.
    pub fn longest(&self, track: &Track) -> usize {
        let Some(mut v) = Viewer::new(track) else {
            return 0;
        };
        let (mut most, mut now) = (0, 0);
        for p in self.pictures(&track.codec, 300) {
            if index::active().is_none() {
                break;
            }
            now = if v.intact(&p) { now + 1 } else { 0 };
            most = most.max(now)
        }
        most
    }
    /// Whether these settings decode the pictures without a fault. `track`
    /// needs only its codec and private data.
    pub fn fits(&self, track: &Track) -> bool {
        let list = self.pictures(&track.codec, 8);
        if list.is_empty() {
            return false;
        }
        let Some(mut v) = Viewer::new(track) else {
            return false;
        };
        let mut good = 0;
        for (i, p) in list.iter().enumerate() {
            if index::active().is_none() {
                return false;
            }
            let fine = v.intact(p);
            if i == 0 && !fine {
                return false;
            }
            good += fine as usize
        }
        good * 4 >= list.len() * 3
    }
}
#[test]
fn key_pictures_tell_their_size() {
    let vp8 = [0x10, 2, 0, 0x9d, 1, 0x2a, 0x80, 2, 0x68, 1];
    assert_eq!(size(&Codec::Vp8, &vp8), Some([640, 360]));
    // Profile 0: colours of BT.601, then the size less one.
    let vp9 = [0x82, 0x49, 0x83, 0x42, 0x20, 0x27, 0xf0, 0x16, 0x70];
    assert_eq!(size(&Codec::Vp9, &vp9), Some([640, 360]));
    assert_eq!(size(&Codec::Vp9, &vp9[..6]), None);
}

#[test]
fn prefix_samples_are_bounded_and_separate_from_suffixes() {
    let mut units = vec![vec![80, 1], vec![78; 4097]];
    units.extend((0..12).map(|n| vec![78, 1, n]));
    let sample = Sample::of(&Codec::Hevc, units.iter().cloned());
    assert_eq!(sample.hdr, units[2..10]);
    assert!(Sample::of(&Codec::Avc, units.into_iter()).hdr.is_empty());
}

#[test]
fn last_slice_stays_within_its_piece_and_cannot_wrap_the_position() {
    let mut scan = Scan {
        pos: 8,
        room: 1024,
        keys: 0,
    };
    let head = [0, 0, 0, 3, 0x65, 0xb8, 0xff];
    assert_eq!(scan.next(&Codec::Avc, &head, &(8..15), None), Some(3));
    assert_eq!(scan.next(&Codec::Avc, &head, &(8..14), None), None);
    scan.pos = u64::MAX - 3;
    assert_eq!(scan.next(&Codec::Avc, &head, &(0..u64::MAX), None), None);
}
