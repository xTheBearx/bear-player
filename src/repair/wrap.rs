// Collect what is left of files that mark their packets: transport and
// program streams, Matroska, AVI and Flash files, and bare streams. Every
// stretch is read as a file of its own behind a header that fits. The parts
// that can be shown go to a new Matroska file.
use super::{
    Done, Job, NOTHING, STOP, boxes, clips, guess, hevc, matroska, near,
    sample::{self, Sample},
    scan::Shape,
    sound, units,
};
use crate::{
    aac,
    containers::{self, element},
    demux::{Codec, Input, Layout, Packet, Track, avi, flv, frames, mkv, number, raw, ts},
    index, le,
    mpeg4::{Flavour, Scan},
    short,
};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    path::Path,
};
/// Bytes in memory followed by a stretch of a file.
struct Joint {
    front: Vec<u8>,
    file: File,
    range: Range<u64>,
    pos: u64,
}
impl Joint {
    fn open(path: &Path, front: &[u8], range: Range<u64>) -> Option<Input> {
        let file = File::open(path).ok()?;
        Input::new(Box::new(Self {
            front: front.to_vec(),
            file,
            range,
            pos: 0,
        }))
    }
}
impl Read for Joint {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let first = self.front.len() as u64;
        let n = if self.pos < first {
            (&self.front[self.pos as usize..]).read(out)?
        } else {
            let at = self.range.start + self.pos - first;
            let left = self.range.end.saturating_sub(at).min(out.len() as u64);
            self.file.seek(SeekFrom::Start(at))?;
            self.file.read(&mut out[..left as usize])?
        };
        self.pos += n as u64;
        Ok(n)
    }
}
impl Seek for Joint {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let len = self.front.len() as u64 + self.range.end - self.range.start;
        self.pos = match to {
            SeekFrom::Start(v) => v,
            SeekFrom::End(v) => len.saturating_add_signed(v),
            SeekFrom::Current(v) => self.pos.saturating_add_signed(v),
        };
        Ok(self.pos)
    }
}
/// What stands before the packets of a file.
#[derive(Clone, Default)]
struct Front {
    bytes: Vec<u8>,
    /// The descriptions of the tracks as they are in the file, with the number
    /// of each in a Matroska file.
    raw: Vec<(usize, Vec<u8>)>,
    /// Pictures per second of the streams of an AVI file.
    rates: Vec<f64>,
    /// Some streams have no description.
    partial: bool,
}
/// Matroska: everything up to the first cluster, or the track list alone.
fn matroska_front(input: &mut Input, pos: u64) -> Option<Front> {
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
                let list = input.get(body, n)?.to_vec();
                let raw: Vec<_> = mkv::entries(&list)
                    .into_iter()
                    .map(|(i, e)| (i, e.to_vec()))
                    .collect();
                if raw.is_empty() {
                    return None;
                }
                let tracks = matroska::element(0x1654ae6b, &[&list]);
                return Some(Front {
                    bytes: [matroska::start(web, &info), tracks].concat(),
                    raw,
                    ..Front::default()
                });
            }
            0x1f43b675 => return None,
            _ => (),
        }
        at = end
    }
    None
}
fn avi_header(list: &[u8]) -> Vec<u8> {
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
    for (kind, data) in crate::chunks(list.get(4..)?, false) {
        if kind == b"avih" {
            count = le(data, 24).unwrap_or(0)
        }
        if kind == b"LIST" && data.starts_with(b"strl") {
            let part = |name: &[u8]| crate::chunks(&data[4..], false).find(|c| c.0 == name);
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
    })
}
const FLASH: &[u8] = b"FLV\x01\x05\0\0\0\x09\0\0\0\0";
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
fn front(input: &mut Input, shape: Shape, pos: u64) -> Option<Front> {
    match shape {
        Shape::Matroska => matroska_front(input, pos),
        Shape::Avi => avi_front(input, pos),
        Shape::Flash => flash_front(input, pos),
        _ => None,
    }
}
/// The front of a healthy file.
fn healthy(path: &Path, shape: Shape) -> Option<Front> {
    let mut input = super::open(path).ok()?;
    let pos = match shape {
        Shape::Avi => input.find(0, 1 << 16, 12, |b| {
            b.starts_with(b"LIST") && b.get(8..12) == Some(b"hdrl")
        })?,
        Shape::Flash => input.peek(0, 4).starts_with(b"FLV\x01").then_some(0)?,
        _ => 0,
    };
    front(&mut input, shape, pos)
}
fn parse(input: &mut Input, shape: Shape) -> Option<Layout> {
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
    Some(l)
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
fn shows(t: &Track) -> bool {
    t.codec.video() || !t.codec.audio() && t.size[0] > 0
}
/// A stretch that was read, and the pictures and sound to take from it.
struct Stretch {
    input: Input,
    layout: Layout,
    clips: Vec<Clip>,
}
struct Clip {
    /// Packets of every track with their times in the clip.
    lists: Vec<Vec<Packet>>,
    length: f64,
    /// Size of the pictures.
    size: [usize; 2],
}
/// Sound of other files can have the same times. Rows that overlap longer ones
/// are left out.
fn single(list: Vec<Packet>) -> Vec<Packet> {
    let mut rows: Vec<Vec<Packet>> = vec![];
    for p in list {
        match rows.last_mut().and_then(|r| Some((r.last()?.time, r))) {
            Some((t, r)) if p.time > t && p.time < t + 0.5 => r.push(p),
            _ => rows.push(vec![p]),
        }
    }
    let ends = |r: &[Packet]| (r[0].time, r[r.len() - 1].time);
    rows.sort_by(|a, b| {
        let long = |r: &[Packet]| ends(r).1 - ends(r).0;
        long(b).total_cmp(&long(a))
    });
    let mut out: Vec<Vec<Packet>> = vec![];
    for r in rows.into_iter().take(1000) {
        let (a, b) = ends(&r);
        if out.iter().map(|o| ends(o)).all(|o| b < o.0 || a > o.1) {
            out.push(r)
        }
    }
    out.sort_by(|a, b| a[0].time.total_cmp(&b[0].time));
    out.concat()
}
/// Move pictures together that have a gap between them, which comes from a
/// clock of other data in front.
fn close(list: &mut [Packet], step: f64) {
    let mut order: Vec<usize> = (0..list.len()).collect();
    order.sort_by(|&a, &b| list[a].time.total_cmp(&list[b].time));
    let mut start = 0;
    for k in 1..order.len() {
        let gap = list[order[k]].time - list[order[k - 1]].time - step;
        if gap > 0.5 {
            // The longer side keeps its times.
            let (moved, by) = if k - start < order.len() - k {
                (&order[..k], gap)
            } else {
                (&order[k..], -gap)
            };
            for &i in moved {
                list[i].time += by
            }
            start = k
        }
    }
}
/// Size of pictures and the unit that has it.
type Look = ([usize; 2], Vec<u8>);
fn describe_sets(t: &mut Track, look: &Option<Look>) {
    if let Some((_, s)) = look {
        t.private = [&[0, 0, 0, 1], &s[..]].concat()
    }
}
/// Whether a unit holds pictures.
fn slice(codec: &Codec, unit: &[u8]) -> bool {
    unit.first().is_some_and(|b| match codec {
        Codec::Avc => matches!(b & 31, 1..=5),
        _ => b >> 1 & 63 < 32,
    })
}
/// The rows of pictures that decode without a fault.
fn whole(input: &mut Input, t: &Track, list: Vec<Packet>) -> Option<Vec<Vec<Packet>>> {
    let mut out: Vec<Vec<Packet>> = vec![];
    let mut viewer = None;
    let mut key = f64::MIN;
    for p in list {
        index::active()?;
        if viewer.is_none() && p.key {
            viewer = clips::Viewer::new(t);
            key = p.time;
            out.push(vec![])
        }
        let Some(v) = &mut viewer else { continue };
        let data = t.data(input, &p)?;
        // The first picture may be followed by some that need earlier ones.
        let kind = |u: &&[u8]| u.first().is_some_and(|b| matches!(b >> 1 & 63, 8 | 9));
        let skipped = t.codec == Codec::Hevc && units(&data, 0).any(|u| kind(&u));
        let slices = units(&data, 0).filter(|u| slice(&t.codec, u)).count();
        let old = v.slices();
        let good = v.intact(&data);
        if good && v.slices() - old == slices {
            out.last_mut()?.push(p)
        } else if p.time >= key && !(skipped && out.last()?.len() < 2) {
            viewer = None
        }
    }
    out.retain(|r| !r.is_empty());
    Some(out)
}
/// Cut a stretch where something is missing and leave out what cannot be
/// shown.
fn cut(input: &mut Input, l: &Layout, shape: Shape, last: bool) -> Option<Vec<Clip>> {
    let main = l
        .tracks
        .iter()
        .position(|t| shows(t) && !t.packets.is_empty());
    let within = |a: f64, b: f64| -> Vec<Vec<Packet>> {
        let list = |(i, t): (usize, &Track)| {
            let near = |p: &&Packet| {
                let half = p.length as f64 / 2.;
                Some(i) != main && t.codec.audio() && p.time + half >= a && p.time + half < b
            };
            let shift = |p: &Packet| Packet {
                time: (p.time - a).max(0.),
                ..*p
            };
            single(t.packets.iter().filter(near).map(shift).collect())
        };
        l.tracks.iter().enumerate().map(list).collect()
    };
    let Some(main) = main else {
        let all = || l.tracks.iter().flat_map(|t| &t.packets);
        let first = all().map(|p| p.time).fold(f64::MAX, f64::min);
        let end = all().map(|p| p.time + p.length as f64).fold(0., f64::max);
        return Some(vec![Clip {
            lists: within(first, end + 1.),
            length: end - first,
            size: [0; 2],
        }]);
    };
    let t = &l.tracks[main];
    let step = if t.fps > 0. { 1. / t.fps } else { 0.04 };
    // Settings among the pictures change where another file begins.
    let codes = matches!(t.codec, Codec::Avc | Codec::Hevc) && frames::nal_size(t) == 0;
    let mut look = |p: &Packet| -> Option<Look> {
        match t.codec {
            Codec::Vp8 | Codec::Vp9 | Codec::Av1 | Codec::Jpeg if p.key => {
                return Some((sample::size(&t.codec, &t.data(input, p)?)?, vec![]));
            }
            Codec::Mpeg => (),
            Codec::Mpeg4(Flavour::Mpeg4(_)) if p.key => {
                return Some((volume(&t.data(input, p)?)?, vec![]));
            }
            _ if codes => (),
            _ => return None,
        }
        if !p.key {
            return None;
        }
        let b = t.data(input, p)?;
        let mut list = units(&b, 0);
        list.find_map(|u| Some((sample::area(&t.codec, u)?, u.to_vec())))
    };
    let mut parts: Vec<Vec<Packet>> = vec![vec![]];
    let mut looks: Vec<Option<Look>> = vec![None];
    let mut before = f64::NAN;
    for p in &t.packets {
        // Times jump where stretches of other files meet.
        let jump = (p.time - before).abs() > 10.;
        let new = look(p);
        let old = looks.last()?;
        let other = matches!((&new, old), (Some(a), Some(b)) if a.0 != b.0);
        if (p.broken || jump || other) && !parts.last()?.is_empty() {
            // The one before may lack its end.
            if t.joined.is_some() || shape == Shape::MpegStream {
                parts.last_mut()?.pop();
            }
            parts.push(vec![]);
            looks.push(None)
        }
        if new.is_some() {
            *looks.last_mut()? = new
        }
        before = p.time;
        parts.last_mut()?.push(*p)
    }
    if t.joined.is_some() && !last || shape == Shape::MpegStream {
        parts.last_mut()?.pop();
    }
    let mut out = vec![];
    let mut own = t.clone();
    own.packets.clear();
    let t = &mut own;
    // Nothing but the pictures themselves shows damage in streams.
    if matches!(shape, Shape::AvcStream | Shape::HevcStream) {
        let (mut all, mut seen) = (vec![], vec![]);
        for (part, look) in parts.into_iter().zip(looks) {
            describe_sets(t, &look);
            for row in whole(input, t, part)? {
                all.push(row);
                seen.push(look.clone())
            }
        }
        (parts, looks) = (all, seen)
    }
    for (part, look) in parts.into_iter().zip(looks) {
        index::active()?;
        if codes {
            describe_sets(t, &look)
        }
        let Some(mut list) = clips::trim(input, t, &part) else {
            continue;
        };
        let seen = clips::Viewer::new(t).and_then(|mut v| {
            v.intact(&t.data(input, &list[0])?);
            Some(v.size())
        });
        if matches!(shape, Shape::Transport(_) | Shape::Program) {
            close(&mut list, step)
        }
        let first = list[0].time;
        let long = |p: &Packet| if p.length > 0. { p.length as f64 } else { step };
        let end = list.iter().map(|p| p.time + long(p)).fold(first, f64::max);
        let mut lists = within(first, end);
        for p in &mut list {
            p.time -= first
        }
        lists[main] = list;
        out.push(Clip {
            lists,
            length: end - first,
            size: look.map(|l| l.0).or(seen).unwrap_or(t.size),
        })
    }
    Some(out)
}
/// The packets of a stream without a description.
struct Lost {
    id: usize,
    list: Vec<Range<u64>>,
    /// Times of the first and the last packet, if the file has any.
    times: [f64; 2],
    track: Track,
    /// How long the packets last, if they tell.
    seconds: f64,
    /// The description from a damaged header.
    form: Vec<u8>,
}
/// Packets of the streams in a stretch without a header.
fn streams(input: &mut Input, shape: Shape) -> Option<Vec<Lost>> {
    let mut out: Vec<Lost> = vec![];
    let mut add = |id: usize, r: Range<u64>, time: f64| match out.iter().position(|s| s.id == id) {
        Some(i) => {
            out[i].list.push(r);
            out[i].times[1] = time
        }
        None if out.len() < 32 => out.push(Lost {
            id,
            list: vec![r],
            times: [time; 2],
            track: Track::new(Codec::Other(String::new()), ""),
            seconds: 0.,
            form: vec![],
        }),
        None => (),
    };
    let mut clock = 0.;
    let mut pos = 0;
    let mut count = 0;
    while pos < input.len && count < 6000 {
        index::active()?;
        count += 1;
        match shape {
            Shape::Matroska => {
                let (id, body, end) = mkv::header(input, pos).unwrap_or((0, 0, None));
                match (id, end) {
                    // What is inside follows.
                    (0x1f43b675 | 0xa0, _) => pos = body,
                    (0xa3 | 0xa1, Some(end)) if end <= input.len => {
                        let b = input.peek(body, 16);
                        let mut s = b;
                        let whole = s.len();
                        let id = containers::vint(&mut s, false)?;
                        let head = (whole - s.len() + 3) as u64;
                        let late = i16::from_be_bytes([*s.first()?, *s.get(1)?]) as f64;
                        // Laced ones do not tell the codec as easily.
                        if s.get(2)? & 6 == 0 && body + head < end {
                            add(id, body + head..end, (clock + late) / 1000.)
                        }
                        pos = end
                    }
                    (0xe7, Some(end)) if end - body <= 8 => {
                        clock = number(input.get(body, (end - body) as usize)?) as f64;
                        pos = end
                    }
                    (0xab | 0xa7 | 0x9b | 0xfb | 0xec | 0xbf | 0x75a2 | 0x75a1, Some(e)) => pos = e,
                    _ => {
                        let mark = |b: &[u8]| b.starts_with(&[0x1f, 0x43, 0xb6, 0x75]);
                        pos = match input.find(pos + 1, input.len, 4, mark) {
                            Some(p) => p,
                            None => break,
                        }
                    }
                }
            }
            Shape::Avi => {
                let h = input.peek(pos, 8).to_vec();
                let id = h
                    .iter()
                    .take(2)
                    .fold(0, |a, v| a * 10 + v.wrapping_sub(48) as usize);
                let n = le(&h, 4)? as u64;
                if id > 99 || pos + 8 + n > input.len {
                    break;
                }
                if n > 0 {
                    add(id, pos + 8..pos + 8 + n, 0.)
                }
                pos += 8 + n.next_multiple_of(2)
            }
            _ => {
                let Some(h) = input.get(pos, 13).map(<[u8]>::to_vec) else {
                    break;
                };
                let n = number(&h[1..4]);
                let skip = match (h[0], h[11] & 15, h[11] >> 4) {
                    (9, 7 | 12, _) => 5,
                    (9, ..) => 1,
                    (8, _, 10) => 2,
                    (8, ..) => 1,
                    (18, ..) => 0,
                    _ => break,
                };
                let settings = skip > 1 && h[12] == 0;
                if h[0] != 18 && !settings && n > skip && pos + 11 + n <= input.len {
                    {
                        let ms = (h[7] as u64) << 24 | number(&h[4..7]);
                        add(
                            h[0] as usize,
                            pos + 11 + skip..pos + 11 + n,
                            ms as f64 / 1000.,
                        )
                    }
                }
                pos += 15 + n
            }
        }
    }
    Some(out)
}
/// Recognise a stream by its packets.
fn describe(
    input: &mut Input,
    lost: &mut Lost,
    notes: &[String],
    report: &(dyn Fn(String) + Sync),
) -> Option<()> {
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
    if let Some(t) = pictures(&data, notes, report) {
        lost.track = t;
        return Some(());
    }
    let most = |test: &dyn Fn(&[u8]) -> bool| {
        data.iter().filter(|b| test(b)).count() * 10 > data.len() * 8
    };
    // A key picture tells more than the others, which have to agree.
    let same = |c: &Codec, b: &[u8]| match c {
        Codec::Av1 => crate::av1::key(b).is_some(),
        Codec::Vp9 => b.first().is_some_and(|v| v >> 6 == 2),
        Codec::Vp8 => b.len() > 3,
        _ => mkv::guess(b).is_some_and(|o| o.codec == *c),
    };
    let guess = |b: &Vec<u8>| {
        let t = mkv::guess(b)?;
        let key = !matches!(t.codec, Codec::Vp8 | Codec::Vp9 | Codec::Av1);
        (key || sample::size(&t.codec, b).is_some()).then_some(t)
    };
    if let Some(mut t) = data.iter().find_map(guess)
        && most(&|b| same(&t.codec, b))
    {
        if matches!(t.codec, Codec::Mpa | Codec::Dolby) {
            let mut splitter = frames::Splitter::new(&t.codec, false);
            for b in &data {
                splitter.push(b)?
            }
            splitter.finish(&mut t)?;
            let all: u64 = lost.list.iter().map(|r| r.end - r.start).sum();
            let known: usize = data.iter().map(Vec::len).sum();
            let length: f64 = t.packets.drain(..).map(|p| p.length as f64).sum();
            lost.seconds = length * all as f64 / known.max(1) as f64
        }
        lost.track = t;
        return Some(());
    }
    let pieces = Sample {
        between: lost.list.clone(),
        ..Sample::default()
    };
    let part = sound::listen(input, Some(&Codec::Avc), &[pieces], &[])?.part();
    let count = lost.list.len() as f64;
    let span = lost.times[1] - lost.times[0];
    // The times in the file tell rates apart that sound the same.
    let own = part.track.rate as f64;
    let rate = match sound::twins(&part).into_iter().min_by_key(|&r| {
        let long = part.step * own / r as f64 * (count - 1.);
        ((long - span).abs() * 1e6) as u64
    }) {
        Some(r) if span > 0.5 => r,
        _ => part.track.rate,
    };
    lost.track = part.track;
    if lost.track.codec == Codec::Aac {
        let i = aac::RATES.iter().position(|&r| r == rate)?;
        lost.track.private = boxes::aac(i, lost.track.channels);
        lost.seconds = part.step * own / rate as f64 * count
    }
    lost.track.rate = rate;
    Some(())
}
/// The size that the headers of MPEG-4 Part 2 tell.
fn volume(b: &[u8]) -> Option<[usize; 2]> {
    let s = Scan::new(Flavour::Mpeg4([0; 4]), b).stream;
    s.ready.then_some(s.size)
}
/// Describe pictures as a damaged header does, if they fit.
fn borrow(input: &mut Input, lost: &mut Lost, known: &[Front]) -> Option<()> {
    for f in known {
        let form = f.raw.get(lost.id).map_or(&[][..], |r| &r.1);
        let Some((codec, private)) = avi::picture(form) else {
            continue;
        };
        // These say more themselves.
        if let Codec::Mpeg4(Flavour::Mpeg4(_)) = codec {
            continue;
        }
        let mut t = Track::new(codec, "");
        // A negative height means rows from top to bottom.
        t.size = [le(form, 4)?, (le(form, 8)? as i32).unsigned_abs() as usize];
        t.bits = short(form, 14)?;
        t.private = private;
        t.fps = f.rates[lost.id];
        let Some(mut v) = clips::Viewer::new(&t) else {
            continue;
        };
        for r in lost.list.iter().take(600) {
            index::active()?;
            let b = input.get(r.start, (r.end - r.start) as usize)?;
            if v.intact(b) {
                lost.track = t;
                lost.form = form.to_vec();
                return Some(());
            }
        }
    }
    None
}
/// In front of every MPEG-4 Part 2 picture.
const PICTURE: [u8; 4] = [0, 0, 1, 0xb6];
/// The description of MPEG-4 Part 2 pictures. Key pictures usually repeat the
/// headers, which tell the size and all settings.
fn part_2(data: &[Vec<u8>]) -> Option<Track> {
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
/// The description of pictures made of units.
fn pictures(data: &[Vec<u8>], notes: &[String], report: &(dyn Fn(String) + Sync)) -> Option<Track> {
    if let Some(t) = part_2(data) {
        return Some(t);
    }
    let most = |test: &dyn Fn(&[u8]) -> bool| {
        data.iter().filter(|b| test(b)).count() * 10 > data.len() * 8
    };
    let lengths = |codec: &Codec, b: &[u8]| {
        let mut at = 0;
        let mut picture = false;
        while at < b.len() && frames::plausible(codec, &b[at..]) {
            picture |= frames::slice(codec, &b[at..]);
            at += 4 + number(&b[at..at + 4]) as usize
        }
        at == b.len() && picture
    };
    let codes = |b: &[u8]| b.starts_with(&[0, 0, 1]) || b.starts_with(&[0, 0, 0, 1]);
    let whole = [Codec::Avc, Codec::Hevc].into_iter();
    let (codec, nal) = match whole.clone().find(|c| most(&|b| lengths(c, b))) {
        Some(c) => (c, 4),
        None if most(&codes) => {
            // Codes above those of slices belong to MPEG-2.
            let mpeg = |b: &[u8]| {
                let mut list = b.windows(4).filter(|w| w[..3] == [0, 0, 1]);
                list.next().is_some_and(|w| matches!(w[3], 0 | 0xb3 | 0xb8))
            };
            if most(&mpeg) {
                return Some(Track::new(Codec::Mpeg, ""));
            }
            let hevc = |b: &[u8]| {
                let mut list = crate::hevc::units(b).filter(|u| u.len() > 5);
                list.next().is_some_and(|u| u[0] & 129 == 0 && u[1] == 1)
            };
            (if most(&hevc) { Codec::Hevc } else { Codec::Avc }, 0)
        }
        None => return None,
    };
    let sample = Sample::of(&codec, data.iter().flat_map(|b| split(b, nal)));
    let mut t = Track::new(codec.clone(), "");
    t.nal = nal;
    let sets = if sample.fits(&t) {
        sample.sets.clone()
    } else {
        guess::video(&codec, &[sample], notes, report)?.sets
    };
    t.private = match nal {
        0 => sets
            .iter()
            .flat_map(|s| [&[0, 0, 0, 1], &s[..]].concat())
            .collect(),
        _ => record(&codec, &sets)?,
    };
    Some(t)
}
fn record(codec: &Codec, sets: &[Vec<u8>]) -> Option<Vec<u8>> {
    match codec {
        Codec::Avc => boxes::avc(sets),
        _ => boxes::hevc(sets, hevc::depth(sets)?),
    }
}
/// Units of a packet with lengths of `nal` bytes, or behind start codes.
fn split(b: &[u8], nal: usize) -> Vec<Vec<u8>> {
    let whole = |u: &[u8]| {
        let zeros = u.iter().rev().take_while(|v| nal == 0 && **v == 0).count();
        u[..u.len() - zeros].to_vec()
    };
    units(b, nal).map(whole).filter(|u| !u.is_empty()).collect()
}
/// Make a header from the packets alone.
fn invent(
    input: &mut Input,
    shape: Shape,
    notes: &[String],
    known: &[Front],
    report: &(dyn Fn(String) + Sync),
) -> Option<Front> {
    let mut tracks: Vec<Lost> = vec![];
    for mut s in streams(input, shape)? {
        index::active()?;
        if borrow(input, &mut s, known).is_some()
            || describe(input, &mut s, notes, report).is_some()
        {
            tracks.push(s)
        }
    }
    if tracks.is_empty() {
        return None;
    }
    for s in &mut tracks {
        let t = &mut s.track;
        if t.codec.video()
            && t.size[0] == 0
            && let Some(mut v) = clips::Viewer::new(t)
        {
            for r in s.list.iter().take(300) {
                let data = input.get(r.start, (r.end - r.start) as usize)?.to_vec();
                v.intact(&data);
                if let Some(size) = sample::size(&t.codec, &data) {
                    t.size = size;
                    break;
                }
                if v.size()[0] > 0 {
                    break;
                }
            }
            if t.size[0] == 0 {
                t.size = v.size()
            }
        }
    }
    match shape {
        Shape::Matroska => {
            let mut raw = vec![];
            for s in &tracks {
                let r = &s.list[0];
                let first = input.peek(r.start, (r.end - r.start).min(256) as usize);
                raw.push((s.id, matroska::entry(&s.track, first, None)?))
            }
            let list = matroska::tracks(&raw);
            let info = matroska::element(0x2ad7b1, &[&matroska::uint(1_000_000)]);
            Some(Front {
                bytes: [matroska::start(false, &info), list].concat(),
                raw,
                ..Front::default()
            })
        }
        Shape::Flash => {
            let mut bytes = FLASH.to_vec();
            for t in tracks.iter().map(|s| &s.track) {
                let (kind, head): (u8, &[u8]) = match t.codec {
                    Codec::Avc => (9, &[0x17, 0, 0, 0, 0]),
                    Codec::Hevc => (9, &[0x1c, 0, 0, 0, 0]),
                    Codec::Aac => (8, &[0xaf, 0]),
                    _ => continue,
                };
                let n = (head.len() + t.private.len()) as u32;
                bytes.push(kind);
                bytes.extend(&n.to_be_bytes()[1..]);
                bytes.extend([0; 7]);
                bytes.extend(head);
                bytes.extend(&t.private);
                bytes.extend((11 + n).to_be_bytes())
            }
            Some(Front {
                bytes,
                ..Front::default()
            })
        }
        _ => {
            pace(&mut tracks);
            let mut list = b"hdrl".to_vec();
            let mut raw = vec![];
            let all = tracks.iter().map(|t| t.id).max()?;
            for i in 0..=all {
                let s = tracks.iter().find(|t| t.id == i);
                let (head, form) = s.map_or((vec![0; 56], vec![0; 40]), stream);
                let chunk = |id: &[u8; 4], b: &[u8]| {
                    let mut out = [&id[..], &(b.len() as u32).to_le_bytes(), b].concat();
                    out.resize(out.len().next_multiple_of(2), 0);
                    out
                };
                let body = [
                    b"strl".to_vec(),
                    chunk(b"strh", &head),
                    chunk(b"strf", &form),
                ];
                list.extend(chunk(b"LIST", &body.concat()));
                raw.push((i, form))
            }
            Some(Front {
                bytes: avi_header(&list),
                raw,
                ..Front::default()
            })
        }
    }
}
/// Pictures of AVI files have no times. Find the rate at which they last as
/// long as the sound.
fn pace(tracks: &mut [Lost]) {
    let video = tracks.iter().position(|t| t.track.codec.video());
    let audio = tracks.iter().position(|t| t.track.codec.audio());
    let Some(v) = video else { return };
    let own = tracks[v].track.fps;
    if own <= 0. {
        tracks[v].track.fps = 25.
    }
    let Some(a) = audio else { return };
    let count = tracks[v].list.len() as f64;
    let s = &tracks[a];
    let bytes: u64 = s.list.iter().map(|r| r.end - r.start).sum();
    let lengths: Vec<(usize, f64)> = match &s.track.pcm {
        Some(f) => {
            let frames = bytes as f64 / f.stride as f64;
            [48000, 44100, 32000]
                .map(|r| (r, frames / r as f64))
                .to_vec()
        }
        None => vec![(s.track.rate, s.seconds)],
    };
    let mut best = (f64::MAX, 0, 25.);
    for (i, (rate, seconds)) in lengths.into_iter().enumerate() {
        // The rate that the pictures tell needs less of a proof.
        let told = (own > 0.).then_some((own, -0.02));
        let common = guess::COMMON.into_iter().enumerate();
        let common = common.map(|(k, fps)| (fps, k as f64 * 5e-4));
        for (fps, more) in told.into_iter().chain(common) {
            let off = (count / seconds / fps).ln().abs() + i as f64 * 15e-4 + more;
            if off < best.0 {
                best = (off, rate, fps)
            }
        }
    }
    if best.0 < 0.1 {
        tracks[a].track.rate = best.1;
        tracks[v].track.fps = best.2
    }
}
/// The two headers of a stream in an AVI file.
fn stream(s: &Lost) -> (Vec<u8>, Vec<u8>) {
    let t = &s.track;
    let word = |v: usize| (v as u32).to_le_bytes();
    let half = |v: usize| (v as u16).to_le_bytes();
    let head = |kind: &[u8; 4], four: [u8; 4], scale, rate, size| {
        let mut b = [&kind[..], &four, &[0; 12]].concat();
        for v in [scale, rate, 0, 0, 0, 0, size, 0, 0] {
            b.extend(word(v))
        }
        b
    };
    if t.codec.video() {
        let four = match t.codec {
            _ if s.form.len() >= 40 => s.form[16..20].try_into().unwrap(),
            Codec::Avc => *b"H264",
            Codec::Hevc => *b"HEVC",
            Codec::Mpeg => *b"mpg2",
            Codec::Vp8 => *b"VP80",
            Codec::Vp9 => *b"VP90",
            Codec::Av1 => *b"AV01",
            Codec::Mpeg4(_) => *b"XVID",
            _ => *b"MJPG",
        };
        let scale = if t.fps.fract() > 0. { 1001 } else { 1000 };
        let rate = (t.fps * scale as f64).round() as usize;
        let form = match s.form.is_empty() {
            true => matroska::bitmap(four, t.size, 24, &t.private),
            false => s.form.clone(),
        };
        return (head(b"vids", four, scale, rate, 0), form);
    }
    let kind = match t.codec {
        Codec::Pcm => 1,
        Codec::Dolby => 0x2000,
        Codec::Aac => 0xff,
        _ => 0x55,
    };
    let bytes: u64 = s.list.iter().map(|r| r.end - r.start).sum();
    let (stride, bits, average) = match &t.pcm {
        Some(f) => (f.stride, t.bits, f.stride * t.rate),
        None => (1, 0, (bytes as f64 / s.seconds.max(1e-3)) as usize),
    };
    let mut form = [half(kind), half(t.channels)].concat();
    form.extend(word(t.rate));
    form.extend(word(average));
    for v in [stride, bits, t.private.len()] {
        form.extend(half(v))
    }
    form.extend(&t.private);
    // One packet of AAC fills a chunk.
    let head = if t.codec == Codec::Aac {
        head(b"auds", [0; 4], 1024, t.rate, 0)
    } else {
        head(b"auds", [0; 4], stride, average, stride)
    };
    (head, form)
}
/// How packets are stored in the new file.
enum Form {
    /// As they are in the file, or as the reader gives them.
    Raw,
    Plain,
    /// Units with their lengths instead of start codes.
    Lengths,
    /// Without the header of every packet.
    Bare,
}
struct Target {
    entry: Vec<u8>,
    form: Form,
    codec: Codec,
}
/// The track as it will be described in the new file.
fn target(
    s: &mut Stretch,
    i: usize,
    front: &Front,
    shape: Shape,
    size: [usize; 2],
) -> Option<Target> {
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
    let mut t = Track {
        packets: vec![],
        joined: None,
        ..t.clone()
    };
    if shows(&t) {
        t.size = size
    }
    let mut form = Form::Plain;
    if matches!(codec, Codec::Avc | Codec::Hevc) && frames::nal_size(&t) == 0 {
        let mut sets = raw::sets(&codec, &t.private);
        for p in &keys {
            let data = s.layout.tracks[i].data(input, p)?;
            for u in split(&data, 0) {
                if sample::role(&codec, &u) == sample::Role::Set && !sets.contains(&u) {
                    sets.push(u)
                }
            }
        }
        t.private = record(&codec, &sets)?;
        form = Form::Lengths
    }
    if codec == Codec::Aac && first[0] == 255 && first.get(1)? >> 1 & 0x7b == 0x78 {
        let rate = (first.get(2)? >> 2 & 15) as usize;
        let channels = (first[2] as usize & 1) << 2 | (*first.get(3)? >> 6) as usize;
        t.private = boxes::aac(rate, channels);
        form = Form::Bare
    }
    Some(Target {
        entry: matroska::entry(&t, &first, raw)?,
        form,
        codec,
    })
}
fn data(s: &mut Stretch, i: usize, p: &Packet, form: &Form) -> Option<Vec<u8>> {
    if let Form::Raw = form {
        return Some(s.input.get(p.pos, p.size as usize)?.to_vec());
    }
    let b = s.layout.tracks[i].data(&mut s.input, p)?;
    Some(match form {
        Form::Lengths => {
            let list = split(&b, 0).into_iter();
            let sized = |u: Vec<u8>| [&(u.len() as u32).to_be_bytes(), &u[..]].concat();
            list.flat_map(sized).collect()
        }
        Form::Bare => b.get(if b.get(1)? & 1 == 0 { 9 } else { 7 }..)?.to_vec(),
        _ => b,
    })
}
/// Encoders of the MPEG-4 family pack a B picture behind the reference that
/// follows it, and an empty picture comes later. At the start of a clip the B
/// picture needs one that is missing, and at the end the empty one can be
/// missing. Decoders then show the B picture in place of the next packet.
/// Returns the packets that should keep only their first picture.
fn pairs(s: &mut Stretch, i: usize, list: &mut Vec<Packet>) -> Vec<u64> {
    if !matches!(s.layout.tracks[i].codec, Codec::Mpeg4(Flavour::Mpeg4(_))) {
        return vec![];
    }
    // Hidden ones that are no empty pictures lack a reference as well.
    list.retain(|p| !p.hidden || p.size < 20);
    let mut cuts: Vec<u64> = list.first().map(|p| p.pos).into_iter().collect();
    for k in (list.len().saturating_sub(8)..list.len()).rev() {
        if list[k].size < 20 {
            break;
        }
        let b = data(s, i, &list[k], &Form::Plain).unwrap_or_default();
        if second(&b).is_some() {
            cuts.push(list[k].pos);
            list.truncate(k + 1);
            break;
        }
    }
    cuts
}
/// Where a second picture begins.
fn second(b: &[u8]) -> Option<usize> {
    let mut starts = b.windows(4).enumerate().filter(|w| w.1 == PICTURE);
    starts.nth(1).map(|w| w.0)
}
/// The tracks of a stretch that belong to those of another one.
fn partners(s: &Stretch, list: &[Target]) -> Vec<Option<usize>> {
    let mut used = vec![];
    let mut next = |t: &Target| {
        let mut all = s.layout.tracks.iter().enumerate();
        let i = all
            .position(|(i, o)| o.codec == t.codec && !o.packets.is_empty() && !used.contains(&i))?;
        used.push(i);
        Some(i)
    };
    list.iter().map(&mut next).collect()
}
/// Name of the codec of the pictures.
fn name(s: &Stretch) -> &str {
    let mut list = s.layout.tracks.iter();
    let track = list.find(|t| shows(t) && !t.packets.is_empty());
    track.map_or("", |t| t.codec.name())
}
impl Job<'_> {
    fn stretch(&self, range: &Range<u64>, front: &Front, shape: Shape) -> Option<Stretch> {
        let mut input = Joint::open(self.path, &front.bytes, range.clone())?;
        let layout = parse(&mut input, shape)?;
        let clips = cut(&mut input, &layout, shape, range.end >= self.map.len)?;
        Some(Stretch {
            input,
            layout,
            clips,
        })
    }
    /// Find a header with which the packets can be used.
    fn header(
        &mut self,
        shape: Shape,
        list: &[Range<u64>],
        good: Option<&Path>,
    ) -> Option<(Front, String)> {
        let kinds: &[&str] = match shape {
            Shape::Matroska => &["mkv", "webm", "mka"],
            Shape::Avi => &["avi", "divx"],
            Shape::Flash => &["flv"],
            _ => return Some(Default::default()),
        };
        // How many of the largest stretches a header fits, and how much there
        // is to see with it.
        let list = &list[..list.len().min(3)];
        let rate = |job: &Self, front: &Front| {
            let mut sum = (0, 0.);
            for r in list {
                let Some(s) = job.stretch(r, front, shape) else {
                    continue;
                };
                let known = |t: &Track| !shows(t) || t.packets.is_empty();
                let blind = s.layout.tracks.iter().all(known) && !front.raw.is_empty();
                // The header of another file may have another size.
                let own = s
                    .layout
                    .tracks
                    .iter()
                    .find(|t| shows(t) && !t.packets.is_empty());
                let own = own.map_or([0; 2], |t| t.size);
                let near = |c: &&Clip| {
                    let mut pairs = own.iter().zip(c.size);
                    own[0] == 0 || pairs.all(|(a, b)| a.abs_diff(b) <= 16)
                };
                let length: f64 = s.clips.iter().filter(near).map(|c| c.length).sum();
                if !blind && length > 0. {
                    sum = (sum.0 + 1, sum.1 + length)
                }
            }
            sum
        };
        if let Some(path) = good {
            let front = healthy(path, shape)?;
            return (rate(self, &front).0 > 0).then_some((front, String::new()));
        }
        // Pieces of other files may have headers as well. One that fits most
        // stretches is enough.
        let enough = |n: usize| n > 0 && n + list.len() / 3 >= list.len();
        let mut best = ((0, 0.), Front::default(), String::new());
        let mut known = vec![];
        for (_, pos) in self.map.heads.clone().into_iter().filter(|h| h.0 == shape) {
            index::active()?;
            if let Some(f) = front(&mut self.input, shape, pos) {
                if f.partial {
                    known.push(f);
                    continue;
                }
                let own = rate(self, &f);
                if own.1 > best.0.1 {
                    best = (own, f, String::new())
                }
            }
        }
        if enough(best.0.0) {
            return Some((best.1, best.2));
        }
        (self.report)("Looking for settings that fit…".into());
        for path in near::list(self.path, kinds) {
            index::active()?;
            let Some(f) = healthy(&path, shape) else {
                continue;
            };
            let own = rate(self, &f);
            if own.1 > best.0.1 {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                best = (own, f, format!("using the settings of {name}"));
                if enough(own.0) {
                    return Some((best.1, best.2));
                }
            }
        }
        for r in list {
            index::active()?;
            let mut input = Joint::open(self.path, &[], r.clone())?;
            let Some(f) = invent(&mut input, shape, &self.map.notes, &known, self.report) else {
                continue;
            };
            let own = rate(self, &f);
            if own.1 > best.0.1 {
                best = (own, f, "with settings derived from its contents".into());
                if enough(own.0) {
                    break;
                }
            }
        }
        (best.0.0 > 0).then_some((best.1, best.2))
    }
    /// Collect the parts of files of this kind.
    pub fn wrapped(&mut self, shape: Shape, good: Option<&Path>) -> Done {
        let islands = self.map.islands.iter().filter(|i| i.shape == shape);
        // Stretches without foreign data tell most.
        let mut list: Vec<(bool, u64, Range<u64>)> = islands
            .map(|i| {
                let long = i.range.end - i.range.start;
                (
                    i.covered > 1 << 18 && i.covered * 20 > long * 19,
                    long,
                    i.range.clone(),
                )
            })
            .collect();
        list.sort_by_key(|v| std::cmp::Reverse((v.0, v.1)));
        let mut list: Vec<Range<u64>> = list.into_iter().map(|v| v.2).collect();
        let found = self.header(shape, &list, good);
        index::active().ok_or(STOP)?;
        let (front, origin) = found.ok_or(match good {
            Some(_) => "The healthy file was made with other settings than the damaged one",
            None => NOTHING,
        })?;
        list.truncate(4096);
        list.sort_by_key(|r| r.start);
        let mut all: Vec<(Range<u64>, Stretch)> = vec![];
        let count = list.len();
        for (i, r) in list.into_iter().enumerate() {
            index::active().ok_or(STOP)?;
            (self.report)(format!(
                "Collecting pictures and sound… {}%",
                i * 100 / count
            ));
            if let Some(s) = self.stretch(&r, &front, shape)
                && !s.clips.is_empty()
            {
                all.push((r, s))
            }
        }
        // Pieces of other files look different and are shorter.
        let mut sums: Vec<((String, [usize; 2]), f64)> = vec![];
        for (_, s) in &all {
            for c in &s.clips {
                let own = (name(s).to_string(), c.size);
                match sums.iter_mut().find(|v| v.0 == own) {
                    Some(v) => v.1 += c.length * c.length,
                    None => sums.push((own, c.length * c.length)),
                }
            }
        }
        let most = sums.into_iter().max_by(|a, b| a.1.total_cmp(&b.1));
        let (own, _) = most.ok_or(NOTHING)?;
        all.retain_mut(|(_, s)| {
            let same = name(s) == own.0;
            s.clips.retain(|c| same && c.size == own.1);
            !s.clips.is_empty()
        });
        let best = all
            .iter()
            .enumerate()
            .max_by_key(|(_, (r, _))| r.end - r.start);
        let best = best.ok_or(NOTHING)?.0;
        let s = &mut all[best].1;
        let mut targets = vec![];
        let mut order: Vec<usize> = (0..s.layout.tracks.len()).collect();
        order.sort_by_key(|&i| !shows(&s.layout.tracks[i]));
        let mut seen = false;
        for i in order {
            let t = &s.layout.tracks[i];
            let picture = shows(t);
            if t.packets.is_empty() || picture && seen || !picture && !t.codec.audio() {
                continue;
            }
            seen |= picture;
            targets.extend(target(s, i, &front, shape, own.1))
        }
        if targets.is_empty() {
            return Err("Files with these codecs cannot be repaired yet".into());
        }
        let web = |t: &Target| {
            let c = &t.codec;
            matches!(
                c,
                Codec::Vp8 | Codec::Vp9 | Codec::Av1 | Codec::Opus | Codec::Vorbis
            )
        };
        let web = targets.iter().all(web);
        let out = self.target(
            if web {
                &["mkv", "webm"]
            } else {
                &["mkv", "mka"]
            },
            "mkv",
        )?;
        let file = self.fresh()?;
        let web = out
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("webm"));
        let fail = |e: io::Error| e.to_string();
        let entries: Vec<_> = targets.iter().map(|t| t.entry.clone()).collect();
        let mut o = matroska::Output::new(file.as_file(), web, &entries).map_err(fail)?;
        let mut at = 0.;
        let mut total = super::Total::default();
        let count = all.len();
        for (n, (_, s)) in all.iter_mut().enumerate() {
            (self.report)(format!("Writing the new file… {}%", n * 100 / count));
            let map = partners(s, &targets);
            for k in 0..s.clips.len() {
                let mut list: Vec<(f64, usize, Packet)> = vec![];
                let mut cuts = vec![];
                for (j, i) in map.iter().enumerate() {
                    let Some(i) = i else { continue };
                    let mut packets = std::mem::take(&mut s.clips[k].lists[*i]);
                    if shows(&s.layout.tracks[*i]) {
                        cuts = pairs(s, *i, &mut packets)
                    }
                    // Pictures are stored before they are shown.
                    let mut times: Vec<f64> = packets.iter().map(|p| p.time).collect();
                    times.sort_by(f64::total_cmp);
                    list.extend(times.into_iter().zip(packets).map(|(t, p)| (t, j, p)))
                }
                let length = s.clips[k].length;
                list.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (_, j, p) in list {
                    index::active().ok_or(STOP)?;
                    let i = map[j].unwrap_or(0);
                    let picture = shows(&s.layout.tracks[i]);
                    let Some(mut b) = data(s, i, &p, &targets[j].form) else {
                        continue;
                    };
                    if picture
                        && cuts.contains(&p.pos)
                        && let Some(at) = second(&b)
                    {
                        b.truncate(at)
                    }
                    let flags = (p.key as u8) << 7 | (p.hidden as u8) << 3;
                    total.used += b.len() as u64;
                    o.add(j, at + p.time, p.length as f64, flags, &b, picture)
                        .map_err(fail)?
                }
                at += length;
                total.parts += 1
            }
        }
        o.finish().map_err(fail)?;
        file.persist_noclobber(&out).map_err(|e| e.to_string())?;
        total.seconds = at;
        let codec = |sound: bool| {
            let mut list = targets.iter().filter(|t| t.codec.audio() == sound);
            list.next().map(|t| t.codec.name().to_string())
        };
        total.video = codec(false).map(|c| (c, own.1));
        total.sound = codec(true);
        Ok((out, self.describe(&total, &origin)))
    }
    /// Copy the parts of sound that marks its packets.
    pub fn bare(&mut self, shape: Shape) -> Done {
        let (end, codec) = match shape {
            Shape::Aac => ("aac", Codec::Aac),
            Shape::Mpa => ("mp3", Codec::Mpa),
            Shape::Dolby => ("ac3", Codec::Dolby),
            _ => return Err("Files of this kind cannot be repaired yet".into()),
        };
        let kinds: &[&str] = match shape {
            Shape::Mpa => &["mp3", "mp2", "mpa"],
            Shape::Dolby => &["ac3", "eac3", "ec3"],
            _ => &["aac", "adts"],
        };
        let out = self.target(kinds, end)?;
        let file = self.fresh()?;
        let mut total = super::Total {
            sound: Some(codec.name().into()),
            ..Default::default()
        };
        let islands = self.map.islands.iter().filter(|i| i.shape == shape);
        let list: Vec<_> = islands.map(|i| i.range.clone()).collect();
        for r in list {
            let mut pos = r.start;
            total.parts += 1;
            while pos < r.end {
                index::active().ok_or(STOP)?;
                // Frames alone, without what lies between them.
                let b = self.input.peek(pos, 1 << 13).to_vec();
                match frames::sync(&codec, &mut None, &b) {
                    Some((rate, n, unit)) if n > 0 && pos + n as u64 <= r.end => {
                        let data = self.input.get(pos, n).ok_or(STOP)?;
                        io::Write::write_all(&mut file.as_file(), data)
                            .map_err(|e| e.to_string())?;
                        total.seconds += unit as f64 / rate as f64;
                        total.used += n as u64;
                        pos += n as u64
                    }
                    _ => pos += 1,
                }
            }
        }
        if total.seconds == 0. {
            return Err(NOTHING.into());
        }
        file.persist_noclobber(&out).map_err(|e| e.to_string())?;
        Ok((out, self.describe(&total, "")))
    }
}
#[test]
fn sound_of_another_file_is_left_out() {
    let row = |start: f64, count: usize| {
        (0..count).map(move |i| Packet::new(0, 10, start + i as f64 * 0.02))
    };
    let list: Vec<Packet> = row(3., 20).chain(row(1., 200)).chain(row(9., 30)).collect();
    let kept = single(list);
    assert_eq!(kept.len(), 230);
    assert!(kept.windows(2).all(|w| w[0].time < w[1].time));
}
#[test]
fn foreign_clocks_do_not_leave_gaps() {
    let times = (0..5)
        .map(|i| i as f64 * 0.04)
        .chain((0..50).map(|i| 90. + i as f64 * 0.04));
    let mut list: Vec<Packet> = times.map(|t| Packet::new(0, 10, t)).collect();
    close(&mut list, 0.04);
    assert!((list[0].time - 89.8).abs() < 1e-6, "{}", list[0].time);
    assert!((list[54].time - 91.96).abs() < 1e-6);
}
