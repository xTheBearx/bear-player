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
    binary::le,
    binary::short,
    containers::{self, element},
    demux::{Codec, Input, Layout, Packet, Track, avi, flv, frames, mkv, number, raw, ts},
    index,
    mpeg4::{Flavour, Scan},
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
mod headers;
use headers::{FLASH, avi_header, front, healthy, parse, shows};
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
mod formats;
use formats::{Form, PICTURE, part_2, record, split, volume};
struct Target {
    entry: Vec<u8>,
    form: Form,
    codec: Codec,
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
/// The track as it will be described in the new file.
fn target(s: &mut Stretch, i: usize, header: (&Front, Shape), size: [usize; 2]) -> Option<Target> {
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
    let mut t = Track {
        packets: vec![],
        joined: None,
        ..t.clone()
    };
    if shows(&t) {
        t.size = size
    }
    let form = packet_form(&mut t, &first, &keys, (&s.layout.tracks[i], input))?;
    Some(Target {
        entry: matroska::entry(&t, &first, raw)?,
        form,
        codec,
    })
}
fn keep_primary(all: &mut Vec<(Range<u64>, Stretch)>) -> Result<[usize; 2], String> {
    // Pieces of other files look different and are shorter.
    let mut sums: Vec<((String, [usize; 2]), f64)> = vec![];
    for (_, s) in all.iter() {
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
    Ok(own.1)
}
mod matching;
mod selection;
use matching::{data, name, pairs, partners, second};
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
        let mut search = selection::Search::new(shape, list);
        if let Some(path) = good {
            let front = healthy(path, shape)?;
            return search.valid(self, front);
        }
        search.select(self, kinds)
    }
    fn ranked_ranges(&self, shape: Shape) -> Vec<Range<u64>> {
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
        list.into_iter().map(|v| v.2).collect()
    }
    fn collect_stretches(
        &self,
        mut list: Vec<Range<u64>>,
        front: &Front,
        shape: Shape,
    ) -> Result<Vec<(Range<u64>, Stretch)>, String> {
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
            if let Some(s) = self.stretch(&r, front, shape)
                && !s.clips.is_empty()
            {
                all.push((r, s))
            }
        }
        Ok(all)
    }
    fn wrapped_path(&mut self, targets: &[Target]) -> super::Destination {
        let web = |t: &Target| {
            let c = &t.codec;
            matches!(
                c,
                Codec::Vp8 | Codec::Vp9 | Codec::Av1 | Codec::Opus | Codec::Vorbis
            )
        };
        let web = targets.iter().all(web);
        self.target(
            if web {
                &["mkv", "webm"]
            } else {
                &["mkv", "mka"]
            },
            "mkv",
        )
    }
    /// Collect the parts of files of this kind.
    pub fn wrapped(&mut self, shape: Shape, good: Option<&Path>) -> Done {
        let list = self.ranked_ranges(shape);
        let found = self.header(shape, &list, good);
        index::active().ok_or(STOP)?;
        let (front, origin) = found.ok_or(match good {
            Some(_) => "The healthy file was made with other settings than the damaged one",
            None => NOTHING,
        })?;
        let mut all = self.collect_stretches(list, &front, shape)?;
        let size = keep_primary(&mut all)?;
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
        let out = self.wrapped_path(&targets)?;
        let mut total = assemble::save(self, &out, &targets, &mut all)?;
        let codec = |sound: bool| {
            let mut list = targets.iter().filter(|t| t.codec.audio() == sound);
            list.next().map(|t| t.codec.name().to_string())
        };
        total.video = codec(false).map(|c| (c, size));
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
