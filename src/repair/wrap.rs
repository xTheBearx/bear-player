// Collect what is left of files that mark their packets: transport and
// program streams, Matroska, AVI and Flash files, and bare streams. Every
// stretch is read as a file of its own behind a header that fits. The parts
// that can be shown go to a new Matroska file.
use super::{
    Done, Job, NOTHING, STOP, boxes, clips, depth, guess, hevc, matroska, near,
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
mod assemble;
mod bare;
mod invent;
mod output;
mod pictures;
mod preview;
mod segments;
mod streams;
use invent::invent;
pub(super) use preview::sample as preview_sample;
use segments::cut;
use streams::streams;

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
    /// Guesses belong to one proposed header and one stream within it.
    inferred: Vec<(usize, depth::State)>,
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
        ..Front::default()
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
/// The size that the headers of MPEG-4 Part 2 tell.
fn volume(b: &[u8]) -> Option<[usize; 2]> {
    let s = Scan::new(Flavour::Mpeg4([0; 4]), b).stream;
    s.ready.then_some(s.size)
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
        let rate = |job: &Self, front: &Front, neighbor: bool| {
            let mut sum = (0, 0.);
            for r in list {
                let Some(s) = job.stretch(r, front, shape) else {
                    continue;
                };
                let allow_hevc = !neighbor;
                let length = pictures::duration(&s, front, allow_hevc);
                if length > 0. {
                    sum = (sum.0 + 1, sum.1 + length)
                }
            }
            sum
        };
        if let Some(path) = good {
            let front = healthy(path, shape)?;
            let fits = rate(self, &front, false).0 > 0;
            return fits.then_some((front, String::new()));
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
                let own = rate(self, &f, false);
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
            let own = rate(self, &f, true);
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
            let Some(f) = invent(&mut input, shape, &known, self) else {
                continue;
            };
            let own = rate(self, &f, false);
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
        let targets = self.targets(s, &front, shape)?;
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
        let mut total = assemble::save(self, &out, &targets, &mut all)?;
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
        let file = self.audio_file(&out)?;
        let (total, packets) = self.copy_audio(shape, codec, &file, &out)?;
        if total.seconds == 0. {
            return Err(NOTHING.into());
        }
        self.finish_audio(file, &out, &total, packets)?;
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
