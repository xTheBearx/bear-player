// Read a bounded sample from a recording that lost its track headers.
use super::{
    formats::split,
    input::Joint,
    pictures,
    streams::{Lost, streams},
};
use crate::{
    demux::{Codec, Input},
    index,
    repair::{
        sample::Sample,
        scan::{Island, Shape},
    },
};
use std::path::Path;

pub(super) fn payload(input: &mut Input, lost: &Lost) -> Option<Vec<Vec<u8>>> {
    let mut data = vec![];
    let mut room = 48usize << 20;
    for r in lost.list.iter().take(600) {
        let n = (r.end - r.start) as usize;
        if n > room {
            break;
        }
        room -= n;
        data.push(input.get(r.start, n)?.to_vec())
    }
    Some(data)
}

pub(in crate::repair) fn sample(path: &Path, i: &Island) -> Option<Sample> {
    let shape = i.shape;
    if !matches!(shape, Shape::Avi | Shape::Flash | Shape::Matroska) {
        return None;
    }
    let mut input = Joint::open(path, &[], i.range.clone())?;
    for lost in streams(&mut input, shape)? {
        index::active()?;
        let data = payload(&mut input, &lost)?;
        if let Some((Codec::Hevc, nal)) = pictures::format(&data) {
            let units = data.iter().flat_map(|p| split(p, nal));
            return Some(Sample::of(&Codec::Hevc, units));
        }
    }
    None
}
