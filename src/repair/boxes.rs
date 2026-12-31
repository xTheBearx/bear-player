// Boxes of MP4 and MOV files: descriptions of tracks made from their settings
// alone, and tables for packets at new places.
use super::parts::{Kind, Part};
use crate::{
    binary::be,
    bits::Writer,
    containers::{atom, atoms},
};
pub fn boxed(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let body: usize = parts.iter().map(|p| p.len()).sum();
    let mut out = ((8 + body) as u32).to_be_bytes().to_vec();
    out.extend(kind);
    for p in parts {
        out.extend(*p)
    }
    out
}
pub fn list(values: impl IntoIterator<Item = u32>) -> Vec<u8> {
    values.into_iter().flat_map(u32::to_be_bytes).collect()
}
/// Equal neighbours as counts and values.
fn runs(values: impl Iterator<Item = i64>) -> Vec<u8> {
    let mut runs: Vec<(u32, i64)> = vec![];
    for v in values {
        match runs.last_mut() {
            Some((n, last)) if *last == v => *n += 1,
            _ => runs.push((1, v)),
        }
    }
    let pairs = runs.iter().flat_map(|&(n, v)| [n, v as u32]);
    [list([0, runs.len() as u32]), list(pairs)].concat()
}
/// Replace the length in a header box, of either version. Dates belong to the
/// healthy file and are removed.
pub fn header(b: &[u8], field: usize, ticks: u64) -> Option<Vec<u8>> {
    let mut b = b.to_vec();
    let wide = *b.first()? == 1;
    // Behind the flags, two dates, and the numbers in between.
    let (dates, width) = if wide { (16, 8) } else { (8, 4) };
    b.get_mut(4..4 + dates)?.fill(0);
    let at = 4 + dates + field;
    let value = if wide {
        ticks
    } else {
        ticks.min(u32::MAX as u64 - 1)
    };
    b.get_mut(at..at + width)?
        .copy_from_slice(&value.to_be_bytes()[8 - width..]);
    Some(b)
}
/// The track description with new tables. `places` has the packets in decoding
/// order with their new positions.
pub fn describe(part: &Part, places: &[(u64, u32)], movie: u64) -> Option<Vec<u8>> {
    let model = &part.model;
    let media = atom(model, b"mdia")?;
    let info = atom(media, b"minf")?;
    let head = atom(media, b"mdhd")?;
    let scale = be(head, if *head.first()? == 1 { 20 } else { 12 })? as f64;
    let timing = Timing::new(part, scale)?;
    let tables = sample_tables(part, places, atom(info, b"stbl")?, &timing)?;
    let body = media_box(media, info, &tables, timing.end as u64)?;
    let early = timing.early;
    let length = (part.seconds() * movie as f64) as u64;
    let mut out = boxed(b"tkhd", &[&header(atom(model, b"tkhd")?, 8, length)?]);
    if early > 0 {
        let edit = list([0, 1, length as u32, early as u32, 0x10000]);
        out.extend(boxed(b"edts", &[&boxed(b"elst", &[&edit])]))
    }
    out.extend(boxed(b"mdia", &[&body]));
    Some(boxed(b"trak", &[&out]))
}

struct Timing {
    scale: f64,
    decode: Vec<i64>,
    end: i64,
    shift: Vec<i64>,
    early: i64,
}

impl Timing {
    fn append_steps(&self, tables: &mut Vec<u8>) {
        let Timing {
            decode,
            end,
            shift,
            early,
            ..
        } = self;
        let next = decode.iter().skip(1).chain([end]);
        let steps = decode.iter().zip(next).map(|(a, b)| (b - a).max(0));
        tables.extend(boxed(b"stts", &[&runs(steps)]));
        if shift.iter().any(|&s| s != 0) {
            tables.extend(boxed(b"ctts", &[&runs(shift.iter().map(|s| s + early))]))
        }
    }

    fn new(part: &Part, scale: f64) -> Option<Self> {
        let packets = &part.track.packets;
        let ticks = |t: f64| (t * scale).round() as i64;
        // Decoding times are the display times in ascending order.
        let mut decode: Vec<i64> = packets.iter().map(|p| ticks(p.time)).collect();
        decode.sort();
        let end = ticks(part.seconds()).max(decode.last()? + 1);
        let shift: Vec<i64> = packets
            .iter()
            .zip(&decode)
            .map(|(p, d)| ticks(p.time) - d)
            .collect();
        let early = -shift.iter().min()?;
        Some(Self {
            scale,
            decode,
            end,
            shift,
            early,
        })
    }
}

fn sample_tables(
    part: &Part,
    places: &[(u64, u32)],
    table: &[u8],
    timing: &Timing,
) -> Option<Vec<u8>> {
    let pcm = match part.kind {
        Kind::Pcm(stride, unit, _) => Some((stride, unit)),
        _ => part.track.pcm.as_ref().map(|f| (f.stride, f.unit)),
    };
    let mut tables = boxed(b"stsd", &[atom(table, b"stsd")?]);
    if let Some(layout) = pcm {
        let step = timing.scale as i64 / part.track.rate.max(1) as i64;
        tables.extend(pcm_tables(places, table, layout, step)?);
    } else {
        tables.extend(packet_tables(part, places, timing));
    }
    let offsets: Vec<u8> = places.iter().flat_map(|p| p.0.to_be_bytes()).collect();
    tables.extend(boxed(b"co64", &[&list([0, places.len() as u32]), &offsets]));
    Some(tables)
}

fn pcm_tables(
    places: &[(u64, u32)],
    table: &[u8],
    (stride, unit): (usize, usize),
    step: i64,
) -> Option<Vec<u8>> {
    let mut tables = vec![];
    if stride == 0 || unit == 0 {
        return None;
    }
    let divisor = u32::try_from(stride).ok()?;
    let units = u32::try_from(unit).ok()?;
    let frames = |n: u32| (n / divisor).checked_mul(units);
    let mut chunks = vec![];
    let mut total = 0u32;
    for (i, &(_, bytes)) in places.iter().enumerate() {
        let n = frames(bytes)?;
        total = total.checked_add(n)?;
        chunks.extend([i as u32 + 1, n, 1]);
    }
    tables.extend(boxed(b"stts", &[&list([0, 1, total, step.max(1) as u32])]));
    let old = atom(table, b"stsz").and_then(|b| be(b, 4));
    let size = old.filter(|&n| n > 0).unwrap_or(stride / unit);
    tables.extend(boxed(b"stsz", &[&list([0, size as u32, total])]));
    tables.extend(boxed(
        b"stsc",
        &[&list([0, places.len() as u32]), &list(chunks)],
    ));
    Some(tables)
}

fn packet_tables(part: &Part, places: &[(u64, u32)], timing: &Timing) -> Vec<u8> {
    let mut tables = vec![];
    let packets = &part.track.packets;
    let count = packets.len() as u32;
    timing.append_steps(&mut tables);
    if part.track.codec.video() && packets.iter().any(|p| !p.key) {
        let keys: Vec<u32> = (1..)
            .zip(packets)
            .filter(|p| p.1.key)
            .map(|p| p.0)
            .collect();
        tables.extend(boxed(
            b"stss",
            &[&list([0, keys.len() as u32]), &list(keys)],
        ))
    }
    tables.extend(boxed(
        b"stsz",
        &[&list([0, 0, count]), &list(places.iter().map(|p| p.1))],
    ));
    tables.extend(boxed(b"stsc", &[&list([0, 1, 1, 1, 1])]));

    tables
}

fn media_box(media: &[u8], info: &[u8], tables: &[u8], end: u64) -> Option<Vec<u8>> {
    let head = atom(media, b"mdhd")?;
    // Everything apart from the tables stays as it is in the model.
    let mut inner = vec![];
    for (kind, data) in atoms(info).filter(|(k, _)| *k != b"stbl") {
        inner.extend(boxed(kind.try_into().ok()?, &[data]))
    }
    inner.extend(boxed(b"stbl", &[tables]));
    let mut body = boxed(b"mdhd", &[&header(head, 4, end)?]);
    for (kind, data) in atoms(media).filter(|(k, _)| !matches!(*k, b"mdhd" | b"minf")) {
        body.extend(boxed(kind.try_into().ok()?, &[data]))
    }
    body.extend(boxed(b"minf", &[&inner]));
    Some(body)
}

/// Movie header for a file without a model.
pub fn movie() -> Vec<u8> {
    let head = [list([0, 0, 0, 1000, 0, 0x10000, 0x1000000, 0, 0]), matrix()];
    boxed(
        b"mvhd",
        &[&head.concat(), &list([0, 0, 0, 0, 0, 0, u32::MAX - 1])],
    )
}
fn matrix() -> Vec<u8> {
    list([0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000])
}
/// The parts of a track description that do not depend on its packets.
fn track(kind: &[u8; 4], scale: usize, size: [usize; 2], entry: Vec<u8>) -> Vec<u8> {
    let sound = kind == b"soun";
    let id = 1 + sound as u32;
    let volume = if sound { 0x1000000 } else { 0 };
    let head = [
        list([3, 0, 0, id, 0, 0, 0, 0, 0, volume]),
        matrix(),
        list(size.map(|v| (v as u32) << 16)),
    ];
    let name: &[u8] = if sound { b"Sound\0" } else { b"Video\0" };
    let kinds = [&[0; 8], &kind[..], &[0; 12], name].concat();
    let info = track_info(sound, entry);
    let media = [
        // The language is not known.
        boxed(b"mdhd", &[&list([0, 0, 0, scale as u32, 0, 0x55c40000])]),
        boxed(b"hdlr", &[&kinds]),
        boxed(b"minf", &[&info]),
    ]
    .concat();
    [boxed(b"tkhd", &[&head.concat()]), boxed(b"mdia", &[&media])].concat()
}
fn track_info(sound: bool, entry: Vec<u8>) -> Vec<u8> {
    let special = if sound {
        boxed(b"smhd", &[&[0; 8]])
    } else {
        boxed(b"vmhd", &[&[0, 0, 0, 1], &[0; 8]])
    };
    let place = boxed(b"dref", &[&list([0, 1]), &boxed(b"url ", &[&list([1])])]);
    let table = boxed(b"stsd", &[&list([0, 1]), &entry]);
    [
        special,
        boxed(b"dinf", &[&place]),
        boxed(b"stbl", &[&table]),
    ]
    .concat()
}
/// Units of time in which pictures of common rates last a whole number.
pub fn scale(fps: f64) -> usize {
    let slow = fps * 1.001;
    let whole = |v: f64| (v - v.round()).abs() < 1e-3 * v;
    if whole(fps) || !whole(slow) {
        fps.round().max(1.) as usize * 1000
    } else {
        slow.round() as usize * 1000
    }
}
/// Describe pictures. `extra` holds the boxes with the decoder's settings.
pub fn picture(name: &[u8; 4], size: [usize; 2], fps: f64, extra: &[u8]) -> Vec<u8> {
    let [w, h] = size.map(|v| v as u16).map(u16::to_be_bytes);
    let entry = boxed(
        name,
        &[
            &[0, 0, 0, 0, 0, 0, 0, 1],
            &[0; 16],
            &w,
            &h,
            &list([0x480000, 0x480000, 0]),
            &[0, 1],
            &[0; 32],
            &[0, 24, 255, 255],
            extra,
        ],
    );
    track(b"vide", scale(fps), size, entry)
}
fn sets(list: &[&[u8]]) -> Vec<u8> {
    let sized = |s: &&[u8]| [&(s.len() as u16).to_be_bytes(), *s].concat();
    list.iter().flat_map(sized).collect()
}
/// The record of H.264 parameter sets.
pub fn avc(list: &[Vec<u8>]) -> Option<Vec<u8>> {
    let of = |kind: u8| -> Vec<&[u8]> {
        let list = list.iter().filter(|s| s[0] & 31 == kind);
        list.map(|s| &s[..]).take(31).collect()
    };
    let (sps, pps) = (of(7), of(8));
    let first = *sps.first()?;
    let mut out = vec![1];
    out.extend(first.get(1..4)?);
    out.extend([255, 0xe0 | sps.len() as u8]);
    out.extend(sets(&sps));
    out.push(pps.len() as u8);
    out.extend(sets(&pps));
    if first[1] >= 100 && first[1] != 118 && first[1] != 128 {
        let mut r = crate::bits::Bits::new(first.get(4..)?);
        r.ue()?;
        let format = r.ue()? as u8;
        out.extend([252 | format, 248 | r.ue()? as u8, 248 | r.ue()? as u8, 0])
    }
    Some(out)
}
/// The record of H.265 parameter sets.
pub fn hevc(list: &[Vec<u8>], depth: usize) -> Option<Vec<u8>> {
    let of = |kind: u8| -> Vec<&[u8]> {
        let list = list.iter().filter(|s| s[0] >> 1 == kind);
        list.map(|s| &s[..]).collect()
    };
    let mut plain = vec![];
    crate::repair::plain(of(33).first()?, &mut plain);
    let mut out = vec![1];
    // Profile, tier and level, behind two bytes of header and one of layers.
    out.extend(plain.get(3..15)?);
    let depth = 248 | (depth - 8) as u8;
    out.extend([0xf0, 0, 252, 253, depth, depth, 0, 0]);
    out.push(((plain[2] >> 1 & 7) + 1) << 3 | (plain[2] & 1) << 2 | 3);
    let kinds: Vec<_> = [32, 33, 34, 39]
        .into_iter()
        .filter(|&k| !of(k).is_empty())
        .collect();
    out.push(kinds.len() as u8);
    for k in kinds {
        let list = of(k);
        out.extend([128 | k, 0, list.len() as u8]);
        out.extend(sets(&list))
    }
    Some(out)
}
/// Describe sound. Rates above 65535 only fit the newer description.
pub fn sound(name: &[u8; 4], source: &crate::demux::Track, bits: usize, extra: &[u8]) -> Vec<u8> {
    let (rate, channels) = (source.rate, source.channels);
    let half = |v: usize| (v as u16).to_be_bytes();
    let entry = boxed(
        name,
        &[
            &[0, 0, 0, 0, 0, 0, 0, 1],
            &[0; 8],
            &half(channels),
            &half(bits),
            &[0; 4],
            &half(if rate > 65535 { 0 } else { rate }),
            &[0; 2],
            extra,
        ],
    );
    track(b"soun", rate, [0; 2], entry)
}
/// Describe plain samples in the way of QuickTime.
pub fn samples(rate: usize, channels: usize, bits: usize, big: bool) -> Vec<u8> {
    let flags = 4 | 8 | (big as u32) << 1;
    let bytes = channels * bits / 8;
    let entry = boxed(
        b"lpcm",
        &[
            &[0, 0, 0, 0, 0, 0, 0, 1, 0, 2, 0, 0, 0, 0, 0, 0],
            &[0, 3, 0, 16, 255, 254, 0, 0, 0, 1, 0, 0],
            &list([72]),
            &(rate as f64).to_be_bytes(),
            &list([channels as u32, 0x7f000000, bits as u32, flags]),
            &list([bytes as u32, 1]),
        ],
    );
    track(b"soun", rate, [0; 2], entry)
}
/// Elementary stream description with an object type and its settings.
pub fn stream(kind: u8, private: &[u8]) -> Vec<u8> {
    let piece = |tag: u8, parts: &[&[u8]]| {
        let body = parts.concat();
        [&[tag, 128, 128, 128, body.len() as u8], &body[..]].concat()
    };
    let special = if private.is_empty() {
        vec![]
    } else {
        piece(5, &[private])
    };
    let decoder = piece(4, &[&[kind, 0x15], &[0; 11], &special]);
    let whole = piece(3, &[&[0, 0, 0], &decoder, &piece(6, &[&[2]])]);
    boxed(b"esds", &[&[0; 4], &whole])
}
/// Settings of AAC Low Complexity.
pub fn aac(idx: usize, channels: usize) -> Vec<u8> {
    Writer::default()
        .put(5, 2)
        .put(4, idx)
        .put(4, channels)
        .put(3, 0)
        .data
        .clone()
}
/// Settings of Dolby Digital, copied from the header of a packet.
pub fn dolby(b: &[u8]) -> Option<Vec<u8>> {
    let mut r = crate::bits::Bits::new(b.get(4..8)?);
    let (rate, size) = (r.get(2)?, r.get(6)?);
    let (kind, mode, coding) = (r.get(5)?, r.get(3)?, r.get(3)?);
    let skip = (coding & 1 != 0 && coding != 1) as usize + (coding & 4 != 0) as usize;
    r.skip(2 * (skip + (coding == 2) as usize))?;
    let low = r.get(1)?;
    let mut w = Writer::default();
    w.put(2, rate).put(5, kind).put(3, mode).put(3, coding);
    w.put(1, low).put(5, size / 2).put(5, 0);
    Some(boxed(b"dac3", &[&w.data]))
}
#[test]
fn rates_and_scales() {
    assert_eq!(scale(30000. / 1001.), 30000);
    assert_eq!(scale(24000. / 1001.), 24000);
    assert_eq!(scale(25.), 25000);
    assert_eq!(aac(3, 2), [0x11, 0x90]);
}

#[test]
fn pcm_sample_counts_must_fit_the_movie_table() {
    let count = |places: &[(u64, u32)], layout| pcm_tables(places, &[], layout, 1);
    assert!(count(&[(0, 16)], (0, 1)).is_none());
    assert!(count(&[(0, 16)], (4, 0)).is_none());
    assert!(count(&[(0, u32::MAX), (1, 1)], (1, 1)).is_none());
    let bytes = count(&[(0, 16), (16, 20)], (4, 1)).unwrap();
    let table = atom(&bytes, b"stsz").unwrap();
    assert_eq!(be(table, 4), Some(4));
    assert_eq!(be(table, 8), Some(9));
}
