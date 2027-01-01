// ISO 14496-12 base media and QuickTime files, whole or fragmented. Sample
// tables are read as far as they are consistent.
use super::*;
mod codecs;
mod descriptions;
mod samples;

mod fragments;
mod metadata;
mod tracks;
use crate::{
    binary::be,
    binary::wave_format,
    chapters,
    containers::{atom, atoms},
    mix,
};
pub use codecs::picture;
use codecs::sound;
use descriptions::describe;
use fragments::fragment;
use metadata::{details, limits, priming};
use samples::samples;
use tracks::movie;
fn word(b: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize)
}
fn long(b: &[u8], p: usize) -> Option<u64> {
    Some(number(b.get(p..p + 8)?))
}
fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim_matches('\0').to_string()
}
fn known(kind: &[u8]) -> bool {
    matches!(
        kind,
        b"ftyp"
            | b"moov"
            | b"mdat"
            | b"free"
            | b"skip"
            | b"wide"
            | b"moof"
            | b"sidx"
            | b"styp"
            | b"pnot"
            | b"uuid"
            | b"mfra"
            | b"meta"
            | b"emsg"
            | b"prft"
            | b"ssix"
            | b"pdin"
            | b"junk"
            | b"udta"
            | b"PICT"
            | b"bloc"
    )
}
pub fn matches(head: &[u8]) -> bool {
    head.len() >= 8 && known(&head[4..8]) && (be(head, 0) >= Some(8) || be(head, 0) < Some(2))
}
struct Element {
    kind: [u8; 4],
    start: u64,
    body: u64,
    end: u64,
}

struct Header {
    size: u64,
    kind: [u8; 4],
    head: u64,
}
impl Header {
    fn read(input: &mut Input, pos: u64) -> Option<Self> {
        let len = input.len;
        let h = input.peek(pos, 16);
        let mut size = be(h, 0)? as u64;
        let kind: [u8; 4] = h.get(4..8)?.try_into().ok()?;
        let mut head = 8;
        if size == 1 && h.len() == 16 {
            size = number(&h[8..16]);
            head = 16
        }
        if size == 0 && known(&kind) {
            size = len - pos
        }

        Some(Self { size, kind, head })
    }
    fn valid(&self, pos: u64, len: u64) -> bool {
        let Self { size, kind, head } = *self;
        size >= head
            && kind.iter().all(|c| c.is_ascii_graphic() || *c == b' ')
            && (known(&kind) || pos.checked_add(size).is_some_and(|e| e <= len))
    }

    fn element(self, pos: u64, len: u64) -> Option<(Element, u64)> {
        let end = pos.checked_add(self.size)?;
        Some((
            Element {
                kind: self.kind,
                start: pos,
                body: pos + self.head,
                end: end.min(len),
            },
            end,
        ))
    }
}
fn resync(input: &mut Input, pos: u64) -> Option<u64> {
    input.find(pos + 1, input.len, 16, |b| {
        b.len() >= 16
            && matches!(&b[4..8], b"moov" | b"moof" | b"mdat" | b"styp" | b"sidx")
            && be(b, 0).is_some_and(|n| n == 1 || (24..1 << 31).contains(&n))
            && (matches!(&b[4..8], b"mdat")
                || matches!(&b[12..16], b"mvhd" | b"mfhd" | b"cmov")
                || b[4] == b's')
    })
}

fn recover(input: &mut Input, pos: u64, list: &[Element], layout: &mut Layout) -> Option<u64> {
    // Trailing garbage after a complete movie is not a fault.
    if list.iter().any(|b: &Element| &b.kind == b"moov") && input.len - pos < 1 << 16 {
        return None;
    }
    layout.damaged = true;

    resync(input, pos)
}
/// Boxes at the top level. After damage the walk goes on at the next box
/// whose name and size make sense.
fn walk(input: &mut Input, layout: &mut Layout) -> Option<Vec<Element>> {
    let mut list = vec![];
    let mut pos = 0;
    while pos + 8 <= input.len {
        index::active()?;
        let len = input.len;
        let header = Header::read(input, pos)?;
        if !header.valid(pos, len) {
            let Some(next) = recover(input, pos, &list, layout) else {
                break;
            };
            pos = next;
            continue;
        }
        let (element, end) = header.element(pos, len)?;
        list.push(element);
        if end > len {
            layout.truncated(len, end);
            break;
        }
        if list.len() > 2_000_000 {
            break;
        }
        pos = end
    }
    Some(list)
}
/// Why a file without a usable index cannot play.
pub fn reason(input: &mut Input) -> String {
    let mut scratch = Layout::new("");
    let boxes = walk(input, &mut scratch).unwrap_or_default();
    if boxes.iter().any(|b| &b.kind == b"moov") {
        return "The file's index is damaged or describes no playable track".into();
    }
    if boxes.iter().any(|b| &b.kind == b"mdat") {
        return "This MP4 has its index (moov) at the end, which is missing. \
                Download the rest, or use File › Repair"
            .into();
    }
    if input.peek(0, 4096).iter().all(|&b| b == 0) {
        return super::START.into();
    }
    "Unsupported or invalid file".into()
}
type TrackModel = (Track, Vec<u8>);
/// The index of a movie and its tracks, each with the box that describes it.
pub fn model(input: &mut Input) -> Option<(Vec<u8>, Vec<TrackModel>)> {
    let layout = parse(input, Holes::default())?;
    let boxes = walk(input, &mut Layout::new(""))?;
    let index = boxes.iter().find(|b| &b.kind == b"moov")?;
    let data = input.get(index.body, (index.end - index.body) as usize)?;
    let data = data.to_vec();
    // The same tracks as in the layout, which leaves odd ones out.
    let models: Vec<_> = atoms(&data)
        .filter(|(k, b)| *k == b"trak" && describe(b, 1.).is_some())
        .map(|t| t.1.to_vec())
        .collect();
    (models.len() == layout.tracks.len()).then_some(())?;
    Some((data, layout.tracks.into_iter().zip(models).collect()))
}
/// Where the media data of a file without an index lies.
pub fn media(input: &mut Input) -> (u64, u64) {
    let found = input.find(0, 1 << 20, 16, |b| b.get(4..8) == Some(b"mdat"));
    let Some(pos) = found else {
        return (0, input.len);
    };
    let head = input.peek(pos, 16).to_vec();
    let size = be(&head, 0).unwrap_or(0) as u64;
    let (body, size) = match head.get(8..16) {
        Some(b) if size == 1 => (pos + 16, number(b)),
        _ => (pos + 8, size),
    };
    // The size is filled in last, if at all.
    let end = pos.saturating_add(size);
    if end > body && end <= input.len {
        (body, end)
    } else {
        (body, input.len)
    }
}
struct State {
    id: usize,
    scale: f64,
    /// Seconds added to media times, from the edit list.
    shift: f64,
    clock: u64,
    /// Defaults of fragments: duration, size and flags.
    extends: [usize; 3],
}

fn brand(input: &mut Input, layout: &mut Layout, boxes: &[Element]) -> Option<()> {
    if let Some(head) = boxes.iter().find(|b| &b.kind == b"ftyp") {
        let b = input.get(head.body, 4)?;
        if b == b"qt  " {
            layout.format = "QuickTime"
        }
        let brand = text(b);
        layout.tag("Brand", brand)
    } else {
        layout.format = "QuickTime"
    }

    Some(())
}
fn movie_data(input: &mut Input, b: &Element) -> Option<Vec<u8>> {
    // A damaged index may be followed by a good one.
    let data = input.get(b.body, (b.end - b.body) as usize)?.to_vec();
    let data = match atom(&data, b"cmov") {
        Some(c) => {
            let c = atom(c, b"cmvd")?;
            let size = be(c, 0).filter(|&n| n < 256 << 20)?;
            crate::inflate::unpack(&c[4..], size)?.get(8..)?.to_vec()
        }
        None => data,
    };

    Some(data)
}
fn read_boxes(
    input: &mut Input,
    layout: &mut Layout,
    boxes: &[Element],
    fragmented: bool,
) -> Option<(bool, Vec<State>)> {
    let mut states = vec![];
    let mut found = false;
    for b in boxes {
        match &b.kind {
            b"moov" => {
                let data = movie_data(input, b)?;
                if !found {
                    found = movie(layout, &data, &mut states, fragmented).is_some();
                    captions(input, layout)
                }
            }
            b"moof" if found => {
                let data = input.get(b.body, (b.end - b.body) as usize)?.to_vec();
                if fragment(layout, &mut states, &data, b.start..input.len).is_none() {
                    layout.damaged = true
                }
            }
            _ => (),
        }
    }

    Some((found, states))
}
fn finish(input: &mut Input, layout: &mut Layout, states: &[State], fragmented: bool) {
    for (t, s) in layout.tracks.iter_mut().zip(states) {
        if fragmented && s.shift < 0. && t.codec.audio() {
            t.skip = -s.shift
        }
    }
    // Parameter sets of the stream itself come before those of the class.
    for t in &mut layout.tracks {
        if t.codec == Codec::Avc
            && t.private.starts_with(&[0, 0, 1])
            && let Some(p) = t.packets.first()
            && mxf::equipped(input.peek(p.pos, (p.size as usize).min(1 << 12)))
        {
            t.private.clear()
        }
    }
    layout.settle();
    layout.damaged |= layout.holes.any();

    estimate(layout, input.len, fragmented);
    layout.origin = layout.damaged.then_some(0.);
}
fn estimate(layout: &mut Layout, len: u64, fragmented: bool) {
    // Packets may lie in parts which have not arrived.
    let end = layout
        .tracks
        .iter()
        .flat_map(|t| t.packets.last())
        .map(|p| p.pos + p.size as u64)
        .max()
        .unwrap_or(0);
    layout.truncated(len, end);
    // Later fragments are missing without a trace of their length.
    if fragmented
        && let Some(r) = layout.holes.ranges().last().filter(|r| r.end >= len)
        && r.start > 0
    {
        let last = layout.tracks.iter().flat_map(|t| t.packets.last());
        let time = last.map(|p| p.time + p.length as f64).fold(0., f64::max);
        layout.duration = layout.duration.max(time * len as f64 / r.start as f64)
    }
}
pub fn parse(input: &mut Input, mut holes: Holes) -> Option<Layout> {
    let mut layout = Layout::new("MP4");
    let boxes = walk(input, &mut layout)?;
    for r in layout.holes.ranges() {
        holes.add(r.clone())
    }
    layout.holes = holes;

    brand(input, &mut layout, &boxes)?;
    let fragmented = boxes.iter().any(|b| &b.kind == b"moof");

    let (found, states) = read_boxes(input, &mut layout, &boxes, fragmented)?;
    if !found {
        layout = salvage(input, &boxes, layout)?
    }

    finish(input, &mut layout, &states, fragmented);
    layout
        .tracks
        .iter()
        .any(|t| !t.packets.is_empty())
        .then_some(layout)
}
fn captions(input: &mut Input, layout: &mut Layout) {
    let mut budget = 16usize << 20;
    for t in layout.tracks.iter_mut().filter(|t| t.codec == Codec::Text) {
        for p in &t.packets {
            let n = p.size as usize;
            if n > budget || index::active().is_none() {
                break;
            }
            budget -= n;
            if let Some(b) = input.get(p.pos, n)
                && let Some(n) = word(b, 0)
                && n > 0
                && let Some(b) = b.get(2..2 + n)
            {
                t.cues.push((
                    p.time,
                    p.time + p.length as f64,
                    String::from_utf8_lossy(b).into_owned(),
                ))
            }
        }
    }
}
/// Without an index only video that carries its own parameters can be found
/// in the media data, H.264 or H.265 with length prefixes.
fn salvage(input: &mut Input, boxes: &[Element], mut layout: Layout) -> Option<Layout> {
    let body = boxes.iter().find(|b| &b.kind == b"mdat")?;
    let t = frames::lengths(input, body.body, body.end)?;
    layout.damaged = true;
    layout.tracks.push(t);
    Some(layout)
}

#[test]
fn unknown_box_requires_a_bounded_printable_header() {
    let mut header = Header {
        kind: *b"test",
        size: 16,
        head: 8,
    };
    assert!(header.valid(10, 26));
    assert!(!header.valid(10, 25));
    header.kind = *b"mdat";
    assert!(header.valid(10, 25));
    header.size = 7;
    assert!(!header.valid(10, 25));
}
