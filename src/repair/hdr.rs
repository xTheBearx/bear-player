// Keep surviving HEVC colour metadata without deriving HDR from bit depth.
use super::*;
use crate::color::Signal;
use crate::demux::raw;
use crate::hevc::probe::{self, Plan};
mod static_hdr;

pub(super) fn record(map: &mut Map, input: &mut Input, pos: u64) -> Option<()> {
    let start = pos.checked_sub(4)?;
    let len = be(input.get(start, 4)?, 0)?;
    if map.hdr.len() >= 32 || !(12..=32).contains(&len) {
        return None;
    }
    let data = input.get(start, len)?;
    let valid = match &data[4..8] {
        b"colr" => colour(data).is_some(),
        b"mdcv" => len == 32,
        b"clli" => len == 12,
        _ => false,
    };
    if valid && !map.hdr.iter().any(|v| v == data) {
        map.hdr.push(data.to_vec());
    }
    Some(())
}

fn colour(data: &[u8]) -> Option<Signal> {
    let kind = data.get(8..12)?;
    if data.get(4..8)? != b"colr" {
        return None;
    }
    let full = match kind {
        b"nclx" if data.len() == 19 => data[18] & 128 != 0,
        b"nclc" if data.len() == 18 => false,
        _ => return None,
    };
    let value = |i: usize| (data[i] == 0).then_some(data[i + 1] as usize);
    Some(Signal {
        primaries: value(12)?,
        transfer: value(14)?,
        matrix: value(16)?,
        full,
    })
}

fn from_notes(text: &str, plan: &Plan) -> Option<Signal> {
    let note = text.strip_prefix("x265 (build ")?;
    let field = |name: &str| {
        note.split_ascii_whitespace()
            .find_map(|s| s.strip_prefix(name))
    };
    let dims = field("input-res=")?.split_once('x')?;
    let [w, h] = plan.size;
    let visible = [w - plan.crop[0], h - plan.crop[1]];
    let size: [usize; 2] = [dims.0.parse().ok()?, dims.1.parse().ok()?];
    if size != visible {
        return None;
    }
    let code = |s| field(s)?.parse::<u8>().ok().map(usize::from);
    Some(Signal {
        primaries: code("colorprim=")?,
        transfer: code("transfer=")?,
        matrix: code("colormatrix=")?,
        full: field("range=") == Some("1"),
    })
}

fn unique(mut values: impl Iterator<Item = Signal>) -> Option<Signal> {
    let first = values.next()?;
    values.all(|v| v == first).then_some(first)
}

pub(super) fn apply(plan: &mut Plan, s: &Sample, map: &Map) {
    let sample = s.sets.iter().filter_map(|b| {
        let (size, _) = hevc::details(b)?;
        (size == plan.size).then(|| probe::signal(b))?
    });
    let boxes = map.hdr.iter().filter_map(|b| colour(b));
    let notes = s.notes.iter().chain(&map.notes);
    let notes = notes.filter_map(|n| from_notes(n, plan));
    let signal = unique(sample)
        .or_else(|| unique(boxes))
        .or_else(|| unique(notes));
    if let Some(v) = signal {
        let codes = [v.primaries, v.transfer, v.matrix];
        if codes.iter().all(|n| *n < 256) && (v.full || codes != [2; 3]) {
            plan.colours = Some((codes, v.full));
        }
    }
}

pub(super) fn enrich(sets: &mut Vec<Vec<u8>>, s: &Sample, map: &Map) {
    let data = static_hdr::from_sources(sets, s, map);
    sets.retain(|u| u.first() != Some(&78));
    sets.extend(data);
}

/// Write matching sample-entry metadata for readers using MP4 colour boxes.
pub(super) fn entry(record: &[u8]) -> Vec<u8> {
    let mut bytes = boxes::boxed(b"hvcC", &[record]);
    let sets = raw::sets(&Codec::Hevc, record);
    if let Some(v) = sets.iter().find_map(|u| probe::signal(u)) {
        let mut payload = b"nclx".to_vec();
        for code in [v.primaries, v.transfer, v.matrix] {
            payload.extend((code as u16).to_be_bytes());
        }
        payload.push(u8::from(v.full) << 7);
        bytes.extend(boxes::boxed(b"colr", &[&payload]));
    }
    bytes.extend(static_hdr::entries(&sets));
    bytes
}
