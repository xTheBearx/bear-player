//! Describe the selected tracks for the recovered Matroska file.
use super::{
    formats::{Form, record, split},
    headers::{Front, shows},
    input::Stretch,
};
use crate::{
    demux::{Codec, Input, Packet, Track, frames, raw},
    repair::{boxes, matroska, sample, scan::Shape},
};
pub(super) struct Target {
    pub(super) entry: Vec<u8>,
    pub(super) form: Form,
    pub(super) codec: Codec,
}
fn key_sets(input: &mut Input, source: &Track, keys: &[Packet]) -> Option<Vec<Vec<u8>>> {
    let codec = source.codec.clone();
    let mut sets = raw::sets(&codec, &source.private);
    for p in keys {
        let data = source.data(input, p)?;
        for u in split(&data, 0) {
            if sample::role(&codec, &u) == sample::Role::Set && !sets.contains(&u) {
                sets.push(u)
            }
        }
    }
    Some(sets)
}
fn packet_form(
    t: &mut Track,
    first: &[u8],
    keys: &[Packet],
    source: (&Track, &mut Input),
) -> Option<Form> {
    let (source, input) = source;
    let codec = t.codec.clone();
    if matches!(codec, Codec::Avc | Codec::Hevc) && frames::nal_size(t) == 0 {
        let sets = key_sets(input, source, keys)?;
        t.private = record(&codec, &sets)?;
        return Some(Form::Lengths);
    }
    if codec == Codec::Aac && *first.first()? == 255 && first.get(1)? >> 1 & 0x7b == 0x78 {
        let rate = (first.get(2)? >> 2 & 15) as usize;
        let channels = (first[2] as usize & 1) << 2 | (*first.get(3)? >> 6) as usize;
        t.private = boxes::aac(rate, channels);
        return Some(Form::Bare);
    }
    Some(Form::Plain)
}
fn recovered_track(t: &Track, size: [usize; 2]) -> Track {
    let mut t = Track {
        packets: vec![],
        joined: None,
        ..t.clone()
    };
    if shows(&t) {
        t.size = size
    }
    t
}
/// The track as it will be described in the new file.
pub(super) fn target(
    s: &mut Stretch,
    i: usize,
    header: (&Front, Shape),
    size: [usize; 2],
) -> Option<Target> {
    let (front, shape) = header;
    let (input, t) = (&mut s.input, &s.layout.tracks[i]);
    let raw = front.raw.get(i).map(|r| &r.1[..]).filter(|r| !r.is_empty());
    let codec = t.codec.clone();
    if let (Shape::Matroska, Some(raw)) = (shape, raw) {
        return Some(Target {
            entry: raw.to_vec(),
            form: Form::Raw,
            codec,
        });
    }
    let list = s.clips.iter().flat_map(|c| &c.lists[i]);
    let keys: Vec<Packet> = list.filter(|p| p.key).take(8).copied().collect();
    let first = t.data(input, keys.first()?)?;
    let mut t = recovered_track(t, size);
    let form = packet_form(&mut t, &first, &keys, (&s.layout.tracks[i], input))?;
    Some(Target {
        entry: matroska::entry(&t, &first, raw)?,
        form,
        codec,
    })
}
