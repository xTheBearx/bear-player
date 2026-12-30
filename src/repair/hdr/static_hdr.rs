// Preserve mastering display and content light level SEI and their MP4 forms.
use super::*;
use crate::bits::Writer;

const DISPLAY: u8 = 137;
const LIGHT: u8 = 144;

fn kind(tag: u8) -> (&'static [u8; 4], usize) {
    if tag == DISPLAY {
        (b"mdcv", 24)
    } else {
        (b"clli", 4)
    }
}

fn number(data: &mut &[u8]) -> Option<usize> {
    let mut value = 0usize;
    loop {
        let (&n, rest) = data.split_first()?;
        *data = rest;
        value = value.checked_add(n as usize)?;
        if n < 255 {
            return Some(value);
        }
    }
}

fn parse(nal: &[u8], tag: u8) -> Option<Vec<u8>> {
    if !nal.starts_with(&[78, 1]) || nal.len() > 4096 {
        return None;
    }
    let mut plain = Vec::new();
    super::super::plain(nal.get(2..)?, &mut plain);
    let mut data = plain.as_slice();
    let mut result = None;
    while data != [128] {
        let payload = number(&mut data)?;
        let size = number(&mut data)?;
        let (bytes, rest) = data.split_at_checked(size)?;
        if payload == tag as usize {
            if result.is_some() || size != kind(tag).1 {
                return None;
            }
            result = Some(bytes.to_vec());
        }
        data = rest;
    }
    result
}

fn agreed(mut data: impl Iterator<Item = Vec<u8>>) -> Option<Vec<u8>> {
    let first = data.next()?;
    data.all(|d| d == first).then_some(first)
}

fn sei(tag: u8, bytes: Vec<u8>) -> Vec<u8> {
    let mut w = Writer::default();
    w.put(16, 0x4e01).put(8, tag as usize).put(8, bytes.len());
    for b in bytes {
        w.put(8, b as usize);
    }
    w.unit()
}

type Units = Vec<Vec<u8>>;
pub(super) fn from_sources(sets: &[Vec<u8>], s: &Sample, map: &Map) -> Units {
    let mut out = vec![];
    for tag in [DISPLAY, LIGHT] {
        let read = |n: &Vec<u8>| parse(n, tag);
        let read_box = |b: &Vec<u8>| {
            let (name, len) = kind(tag);
            let valid = b.get(4..8)? == name && b.len() == 8 + len;
            valid.then(|| b[8..].to_vec())
        };
        let data = agreed(s.hdr.iter().filter_map(read))
            .or_else(|| agreed(sets.iter().filter_map(read)))
            .or_else(|| agreed(map.hdr.iter().filter_map(read_box)));
        if let Some(payload) = data {
            out.push(sei(tag, payload))
        }
    }
    out
}

pub(super) fn entries(sets: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![];
    for tag in [DISPLAY, LIGHT] {
        if let Some(b) = agreed(sets.iter().filter_map(|n| parse(n, tag))) {
            out.extend(boxes::boxed(kind(tag).0, &[&b]));
        }
    }
    out
}

#[test]
fn static_hdr_round_trips_escaped_fields_and_rejects_cut_messages() {
    for tag in [DISPLAY, LIGHT] {
        let mut bytes = vec![0; kind(tag).1];
        bytes[3] = 1;
        let unit = sei(tag, bytes.clone());
        assert_eq!(parse(&unit, tag), Some(bytes));
        for n in 0..unit.len() {
            assert_eq!(parse(&unit[..n], tag), None);
        }
    }
}
