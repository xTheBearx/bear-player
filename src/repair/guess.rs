// Tracks described from settings that were found rather than given: in the
// media data, in its remains, or by trying.
use super::{
    Source, avc, boxes,
    clips::{self, Run},
    hevc,
    parts::{self, Kind, Part},
    sample::{self, Sample},
    scan::{Map, Shape},
    sound::{self, Sound},
};
use crate::{
    demux::{Codec, Input, Packet, Track, frames, raw},
    index,
};
use std::time::{Duration, Instant};
/// Settings of pictures.
pub struct Video {
    pub codec: Codec,
    pub sets: Vec<Vec<u8>>,
    /// Pictures per second, if anything tells.
    pub fps: Option<f64>,
    pub origin: String,
    /// Rebuild both sets of depth-dependent headers from the same plan.
    pub inferred: Option<Box<crate::hevc::probe::Plan>>,
}
impl Video {
    pub fn avc(sets: Vec<Vec<u8>>, origin: &str) -> Self {
        Self {
            codec: Codec::Avc,
            sets,
            fps: None,
            origin: origin.into(),
            inferred: None,
        }
    }

    /// The settings as a record in front of a track.
    pub fn track(&self) -> Option<Track> {
        let mut t = Track::new(self.codec.clone(), "");
        t.private = match self.codec {
            Codec::Avc => boxes::avc(&self.sets)?,
            _ => boxes::hevc(&self.sets, hevc::depth(&self.sets)?)?,
        };
        t.nal = 4;
        Some(t)
    }
}
/// Parameter sets among the pictures, or in what is left of an index.
pub fn own(codec: &Codec, samples: &[Sample], map: &Map) -> Option<Video> {
    let text = "using settings found in the file";
    let local = |s: &Sample| (s.sets.clone(), text);
    let records = map.records.iter().filter(|r| r.0 == *codec);
    let origin = "using what is left of the index";
    let index = records.map(|(c, data)| (raw::sets(c, data), origin));
    let lists = samples.iter().map(local).chain(index);
    let mut found: Vec<(Video, Track)> = vec![];
    for (mut sets, origin) in lists {
        sets.retain(|s| !s.is_empty());
        for sets in groups(codec, sets) {
            let v = Video {
                codec: codec.clone(),
                sets,
                fps: None,
                origin: origin.into(),
                inferred: None,
            };
            if let Some(t) = v.track()
                && !found.iter().any(|f| f.0.sets == v.sets)
                && samples.iter().any(|s| s.fits(&t))
            {
                found.push((v, t))
            }
        }
    }
    best(found, samples)
}
/// Pieces of deleted files can surround the one that matters, but they are
/// shorter.
fn best(mut found: Vec<(Video, Track)>, samples: &[Sample]) -> Option<Video> {
    if found.len() > 1 {
        let most = |t: &Track| samples.iter().map(|s| s.longest(t)).max();
        found.sort_by_cached_key(|f| std::cmp::Reverse(most(&f.1)))
    }
    Some(found.into_iter().next()?.0)
}
/// Parameter sets of several files each on their own. Every sequence set
/// goes with those that follow it.
fn groups(codec: &Codec, sets: Vec<Vec<u8>>) -> Vec<Vec<Vec<u8>>> {
    let mut sizes = sets.iter().filter_map(|s| sample::area(codec, s));
    if sizes.next().is_none_or(|first| sizes.all(|s| s == first)) {
        return vec![sets];
    }
    let mut out = split_sizes(codec, &sets);
    out.truncate(16);
    for group in &mut out {
        shared_sets(group, codec, &sets);
    }
    out
}

fn split_sizes(codec: &Codec, sets: &[Vec<u8>]) -> Vec<Vec<Vec<u8>>> {
    let first = |s: &[u8]| sample::area(codec, s);
    let video = |s: &[u8]| *codec == Codec::Hevc && s[0] >> 1 == 32;
    let mut out: Vec<Vec<Vec<u8>>> = vec![];
    let mut size = None;
    let mut waiting = vec![];
    for s in sets {
        if video(s) {
            waiting.push(s.clone());
            continue;
        }
        let own = first(s);
        if own.is_some() && own != size {
            size = own;
            out.push(vec![])
        }
        if let Some(o) = out.last_mut() {
            o.append(&mut waiting);
            o.push(s.clone())
        }
    }
    out
}

// Parameter sets that are equal in all files were kept only once.
fn shared_sets(group: &mut Vec<Vec<u8>>, codec: &Codec, sets: &[Vec<u8>]) {
    let mask = if *codec == Codec::Avc { 31 } else { 126 };
    for s in sets.iter().filter(|s| sample::area(codec, s).is_none()) {
        if !group.iter().any(|v| v[0] & mask == s[0] & mask) {
            group.push(s.clone());
        }
    }
}
/// Try settings until some fit.
pub fn video(
    codec: &Codec,
    samples: &[Sample],
    notes: &[String],
    report: &(dyn Fn(String) + Sync),
) -> Option<Video> {
    let mut found: Vec<(Video, Track)> = vec![];
    // Unusual sizes only when no sample has a usual one.
    for deep in [false, true] {
        let time = if deep { PATIENCE } else { 2 * PATIENCE };
        let search = &Search {
            deep,
            end: Instant::now() + Duration::from_secs(time),
            report,
        };
        for s in samples {
            if found.iter().any(|f| s.fits(&f.1)) {
                continue;
            }
            if let Some(video) = search.sample(codec, s, notes)? {
                let track = video.track()?;
                found.push((video, track));
            }
        }
        if !found.is_empty() {
            break;
        }
    }
    best(found, samples)
}
/// Seconds that the search through all sizes may take, and half of those for
/// the usual ones.
pub const PATIENCE: u64 = 12;
/// How to search.
pub struct Search<'a> {
    /// All sizes instead of the usual ones.
    pub deep: bool,
    end: Instant,
    pub report: &'a (dyn Fn(String) + Sync),
}
impl Search<'_> {
    /// Notes may be from a different file. Also try without them.
    fn sample(&self, codec: &Codec, s: &Sample, notes: &[String]) -> Option<Option<Video>> {
        let mut lists = vec![&s.notes[..], notes];
        lists.dedup();
        lists.retain(|l| !l.is_empty() && !self.deep);
        lists.push(&[]);
        for notes in lists {
            let video = match codec {
                Codec::Avc => avc::search(s, notes, self),
                _ => hevc::search(s, notes, self),
            };
            index::active()?;
            if video.is_some() {
                return Some(video);
            }
        }
        Some(None)
    }

    pub fn late(&self) -> bool {
        Instant::now() > self.end
    }
}
pub use sound::listen as sound;
/// Whether the sound of a healthy file is of the kind that was heard.
pub fn alike(part: Option<&Part>, heard: Option<&Sound>) -> bool {
    match (part, heard) {
        (None, None) => true,
        (Some(p), Some(s)) => s.matches(p),
        _ => false,
    }
}
/// A source without a model. Descriptions follow when the packets are known.
pub fn source(
    input: &mut Input,
    video: Option<Video>,
    sound: Option<Sound>,
    map: &Map,
) -> Option<Source> {
    let mut parts = vec![];
    let mut origin = String::new();
    if let Some(v) = video {
        parts.push(coded_part(&v)?);
        origin = v.origin
    } else {
        independent_picture(input, map, &mut parts)?;
    }
    parts.extend(sound.map(|s| s.part()));
    super::sort(&mut parts);
    (!parts.is_empty()).then(|| Source {
        moov: boxes::movie(),
        parts,
        bias: None,
        origin,
    })
}
fn independent_picture(input: &mut Input, map: &Map, parts: &mut Vec<Part>) -> Option<()> {
    for i in &map.islands {
        let (codec, kind) = match i.shape {
            Shape::Jpeg => (Codec::Jpeg, Kind::Jpeg),
            Shape::ProRes => (Codec::Other("Apple ProRes".into()), Kind::ProRes),
            _ => continue,
        };
        let mut t = Track::new(codec, "");
        let head = input.peek(i.range.start, 1 << 14);
        (t.size, t.tag) = match kind {
            Kind::Jpeg => (jpeg(head)?, "jpeg".into()),
            _ => prores(head)?,
        };
        parts.push(plain(t, kind, 0.));
        break;
    }
    Some(())
}

fn coded_part(v: &Video) -> Option<Part> {
    let mut t = v.track()?;
    let mut f = frames::Framer::new(&t.codec)?;
    let base = f.prime(raw::sets(&t.codec, &t.private))?;
    t.size = f.size;
    let told = v.fps.or(Some(f.fps).filter(|v| (1. ..500.).contains(v)));
    t.fps = told.unwrap_or(0.);
    Some(plain(
        t,
        Kind::Units(Box::new(f), vec![], base),
        told.map_or(0., |v| 1. / v),
    ))
}
pub fn plain(track: Track, kind: Kind, step: f64) -> Part {
    Part {
        kind,
        ids: parts::names(&track),
        track,
        model: vec![],
        step: if step > 0. { step } else { 1. },
        uneven: false,
        longest: 0,
        pcm_tail: 0,
        open: step == 0.,
    }
}
fn jpeg(b: &[u8]) -> Option<[usize; 2]> {
    let mut at = 2;
    loop {
        let mark = *b.get(at + 1)?;
        let n = u16::from_be_bytes([*b.get(at + 2)?, *b.get(at + 3)?]) as usize;
        if matches!(mark, 0xc0..=0xcf) && !matches!(mark, 0xc4 | 0xc8 | 0xcc) {
            let b = b.get(at + 5..at + 9)?;
            return Some([
                u16::from_be_bytes([b[2], b[3]]) as usize,
                u16::from_be_bytes([b[0], b[1]]) as usize,
            ]);
        }
        at += 2 + n
    }
}
/// Size and kind of ProRes pictures. The kind only affects the label.
fn prores(b: &[u8]) -> Option<([usize; 2], String)> {
    let word = |i: usize| Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize);
    let size = [word(16)?, word(18)?];
    // Bits per pixel at which the profiles differ, and 4:4:4.
    let rate = crate::demux::number(b.get(..4)?) as usize * 8 * 100 / (size[0] * size[1]).max(1);
    let tag = match (b.get(20)? >> 6, rate) {
        (3, _) => "ap4h",
        (_, ..100) => "apco",
        (_, 100..200) => "apcs",
        (_, 200..300) => "apcn",
        _ => "apch",
    };
    (size[0] > 0 && size[1] > 0).then(|| (size, tag.into()))
}
/// Pictures per second, usual ones first.
pub const COMMON: [f64; 12] = [
    30.,
    25.,
    24.,
    30000. / 1001.,
    24000. / 1001.,
    60.,
    50.,
    60000. / 1001.,
    15.,
    120.,
    100.,
    20.,
];
mod timing;
pub use timing::settle;

pub(super) fn model(p: &Part) -> Option<Vec<u8>> {
    let t = &p.track;
    Some(match t.codec {
        Codec::Avc => {
            let extra = boxes::boxed(b"avcC", &[&t.private]);
            boxes::picture(b"avc1", t.size, t.fps, &extra)
        }
        Codec::Hevc => {
            let extra = super::hdr::entry(&t.private);
            boxes::picture(b"hvc1", t.size, t.fps, &extra)
        }
        Codec::Aac | Codec::Mpa | Codec::Dolby | Codec::Alac | Codec::Pcm => sound::model(t)?,
        _ => {
            let name: [u8; 4] = t.tag.as_bytes().try_into().ok()?;
            boxes::picture(&name, t.size, t.fps, &[])
        }
    })
}
