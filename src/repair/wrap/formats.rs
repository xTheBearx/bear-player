//! Read MPEG-4 Part 2 and packet format descriptions.

use crate::{
    demux::{Codec, Track},
    mpeg4::{Flavour, Scan},
    repair::{boxes, hevc, units},
};

/// The size that the headers of MPEG-4 Part 2 tell.
pub(super) fn volume(b: &[u8]) -> Option<[usize; 2]> {
    let s = Scan::new(Flavour::Mpeg4([0; 4]), b).stream;
    s.ready.then_some(s.size)
}
/// In front of every MPEG-4 Part 2 picture.
pub(super) const PICTURE: [u8; 4] = [0, 0, 1, 0xb6];
/// The description of MPEG-4 Part 2 pictures. Key pictures usually repeat the
/// headers, which tell the size and all settings.
pub(super) fn part_2(data: &[Vec<u8>]) -> Option<Track> {
    let place = |b: &[u8]| b.windows(4).position(|w| w == PICTURE);
    // Some packets are only a few bytes that repeat a picture.
    let long = || data.iter().filter(|b| b.len() > 8);
    let good = |b: &&Vec<u8>| b.starts_with(&[0, 0, 1]) && place(b).is_some();
    if long().filter(good).count() * 10 <= long().count() * 8 {
        return None;
    }
    let flavour = Flavour::Mpeg4([0; 4]);
    long()
        .filter_map(|b| Some((b, place(b)?)))
        .find_map(|(b, n)| {
            let head = &b[..n];
            let scan = Scan::new(flavour, head);
            let known = scan.stream.ready && scan.stream.size.iter().all(|&v| v > 0);
            let mut t = Track::new(Codec::Mpeg4(flavour), "");
            t.size = scan.stream.size;
            t.fps = scan.fps();
            t.private = head.to_vec();
            (known && scan.refused().is_none()).then_some(t)
        })
}
pub(super) fn record(codec: &Codec, sets: &[Vec<u8>]) -> Option<Vec<u8>> {
    match codec {
        Codec::Avc => boxes::avc(sets),
        _ => boxes::hevc(sets, hevc::depth(sets)?),
    }
}
/// Units of a packet with lengths of `nal` bytes, or behind start codes.
pub(super) fn split(b: &[u8], nal: usize) -> Vec<Vec<u8>> {
    let whole = |u: &[u8]| {
        let zeros = u.iter().rev().take_while(|v| nal == 0 && **v == 0).count();
        u[..u.len() - zeros].to_vec()
    };
    units(b, nal).map(whole).filter(|u| !u.is_empty()).collect()
}
/// How packets are stored in the new file.
pub(super) enum Form {
    /// As they are in the file, or as the reader gives them.
    Raw,
    Plain,
    /// Units with their lengths instead of start codes.
    Lengths,
    /// Without the header of every packet.
    Bare,
}
