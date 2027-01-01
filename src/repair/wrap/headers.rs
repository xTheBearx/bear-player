//! Read and validate container headers and identify truncated tracks.

use crate::{
    binary::le,
    containers::element,
    demux::{Codec, Input, Layout, Track, avi, flv, mkv, number, raw, ts},
    index,
    repair::{depth, matroska, scan::Shape},
};
use std::path::Path;
/// What stands before the packets of a file.
#[derive(Clone, Default)]
pub(super) struct Front {
    pub(super) bytes: Vec<u8>,
    /// The descriptions of the tracks as they are in the file, with the number
    /// of each in a Matroska file.
    pub(super) raw: Vec<(usize, Vec<u8>)>,
    /// Pictures per second of the streams of an AVI file.
    pub(super) rates: Vec<f64>,
    /// Some streams have no description.
    pub(super) partial: bool,
    /// Guesses belong to one proposed header and one stream within it.
    pub(super) inferred: Vec<(usize, depth::State)>,
}

fn track_list(list: &[u8], web: bool, info: &[u8]) -> Option<Front> {
    let raw: Vec<_> = mkv::entries(list)
        .into_iter()
        .map(|(i, e)| (i, e.to_vec()))
        .collect();
    if raw.is_empty() {
        return None;
    }
    let tracks = matroska::element(0x1654ae6b, &[list]);
    Some(Front {
        bytes: [matroska::start(web, info), tracks].concat(),
        raw,
        ..Front::default()
    })
}
/// Matroska: everything up to the first cluster, or the track list alone.
pub(super) fn matroska_front(input: &mut Input, pos: u64) -> Option<Front> {
    let mut at = pos;
    let mut info = matroska::element(0x2ad7b1, &[&matroska::uint(1_000_000)]);
    let mut web = false;
    for _ in 0..64 {
        let (id, body, end) = mkv::header(input, at)?;
        if id == 0x18538067 {
            at = body;
            continue;
        }
        let end = end?;
        let n = usize::try_from(end - body).ok()?;
        match id {
            0x1a45dfa3 => {
                let data = input.get(body, n.min(1 << 12))?;
                web = element(data, 0x4282) == Some(b"webm")
            }
            0x1549a966 if n < 1 << 16 => info = input.get(body, n)?.to_vec(),
            0x1654ae6b if n < 16 << 20 => {
                return track_list(input.get(body, n)?, web, &info);
            }
            0x1f43b675 => return None,
            _ => (),
        }
        at = end
    }
    None
}
pub(super) fn avi_header(list: &[u8]) -> Vec<u8> {
    [
        b"RIFF\x04\0\0\0AVI LIST",
        &(list.len() as u32).to_le_bytes()[..],
        list,
        b"LIST\x04\0\0\0movi",
    ]
    .concat()
}
/// AVI: the list of headers at `pos`.
fn avi_front(input: &mut Input, pos: u64) -> Option<Front> {
    let n = le(input.get(pos, 12)?, 4)?;
    let list = input.get(pos + 8, n)?.to_vec();
    let mut raw = vec![];
    let mut rates = vec![];
    let mut count = 0;
    for (kind, data) in crate::binary::chunks(list.get(4..)?, false) {
        if kind == b"avih" {
            count = le(data, 24).unwrap_or(0)
        }
        if kind == b"LIST" && data.starts_with(b"strl") {
            let part = |name: &[u8]| crate::binary::chunks(&data[4..], false).find(|c| c.0 == name);
            raw.push((raw.len(), part(b"strf").map_or(vec![], |c| c.1.to_vec())));
            let rate = part(b"strh").and_then(|c| Some(le(c.1, 24)? as f64 / le(c.1, 20)? as f64));
            rates.push(rate.filter(|r| (1. ..=1000.).contains(r)).unwrap_or(0.))
        }
    }
    Some(Front {
        bytes: avi_header(&list),
        partial: raw.iter().filter(|r| !r.1.is_empty()).count() < count,
        raw,
        rates,
        ..Front::default()
    })
}
pub(super) const FLASH: &[u8] = b"FLV\x01\x05\0\0\0\x09\0\0\0\0";
/// Flash: the settings are in packets of their own near the start.
fn flash_front(input: &mut Input, pos: u64) -> Option<Front> {
    let mut at = pos + number(&input.get(pos, 9)?[5..9]) + 4;
    let mut bytes = FLASH.to_vec();
    for _ in 0..64 {
        let Some(h) = input.get(at, 13).map(<[u8]>::to_vec) else {
            break;
        };
        let n = number(&h[1..4]);
        if !matches!(h[0], 8 | 9 | 18) || h[8..11] != [0; 3] {
            break;
        }
        let special = h[0] == 9 && matches!(h[11] & 15, 7 | 12) || h[0] == 8 && h[11] >> 4 == 10;
        if special && h[12] == 0 && n < 1 << 16 {
            bytes.extend(input.get(at, 15 + n as usize)?)
        }
        at += 15 + n
    }
    (bytes.len() > FLASH.len()).then(|| Front {
        bytes,
        ..Front::default()
    })
}
pub(super) fn front(input: &mut Input, shape: Shape, pos: u64) -> Option<Front> {
    match shape {
        Shape::Matroska => matroska_front(input, pos),
        Shape::Avi => avi_front(input, pos),
        Shape::Flash => flash_front(input, pos),
        _ => None,
    }
}
/// The front of a healthy file.
pub(super) fn healthy(path: &Path, shape: Shape) -> Option<Front> {
    let mut input = crate::repair::open(path).ok()?;
    let pos = match shape {
        Shape::Avi => input.find(0, 1 << 16, 12, |b| {
            b.starts_with(b"LIST") && b.get(8..12) == Some(b"hdrl")
        })?,
        Shape::Flash => input.peek(0, 4).starts_with(b"FLV\x01").then_some(0)?,
        _ => 0,
    };
    front(&mut input, shape, pos)
}
pub(super) fn parse(input: &mut Input, shape: Shape) -> Option<Layout> {
    let mut l = match shape {
        Shape::Transport(step) => ts::transport(input, step),
        Shape::Program => ts::program(input),
        Shape::Matroska => mkv::parse(input),
        Shape::Avi => avi::parse(input),
        Shape::Flash => flv::parse(input),
        Shape::AvcStream => raw::stream(input, Codec::Avc),
        Shape::HevcStream => raw::stream(input, Codec::Hevc),
        _ => raw::stream(input, Codec::Mpeg).and_then(|mut l| {
            holes(input, &mut l.tracks[0])?;
            Some(l)
        }),
    }?;
    for t in &mut l.tracks {
        fill_times(t);
    }
    Some(l)
}
fn fill_times(t: &mut Track) {
    // Packets without a time follow the one before.
    let step = if t.fps > 0. { 1. / t.fps } else { 0. };
    let mut next = 0.;
    for p in &mut t.packets {
        if p.time.is_nan() {
            p.time = next
        }
        let long = if p.length > 0. { p.length as f64 } else { step };
        next = p.time + long
    }
}
/// Find other data in a stream by the lack of start codes and note that
/// something is missing there.
fn holes(input: &mut Input, t: &mut Track) -> Option<()> {
    let mut codes = vec![0];
    while let Some(p) = input.find(codes[codes.len() - 1] + 1, input.len, 3, |b| {
        b.starts_with(&[0, 0, 1])
    }) {
        codes.push(p);
        if codes.len() % 1024 == 0 {
            index::active()?
        }
    }
    codes.push(input.len);
    let mut sizes: Vec<u64> = codes.windows(2).map(|w| w[1] - w[0]).collect();
    sizes.sort_unstable();
    let usual = sizes[sizes.len() * 95 / 100];
    for w in codes.windows(2).filter(|w| w[1] - w[0] > 4 * usual + 1024) {
        let next = t.packets.partition_point(|p| p.pos < w[1]);
        if let Some(p) = t.packets.get_mut(next) {
            p.broken = true
        }
    }
    Some(())
}
pub(super) fn shows(t: &Track) -> bool {
    t.codec.video() || !t.codec.audio() && t.size[0] > 0
}
