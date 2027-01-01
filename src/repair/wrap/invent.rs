//! Infer missing track descriptions and rebuild the corresponding container headers.
use super::{
    headers::{FLASH, Front, avi_header},
    pictures, preview,
    streams::{Lost, streams},
};
use crate::{
    aac,
    binary::{le, short},
    demux::{Codec, Input, Track, avi, frames, mkv},
    index,
    mpeg4::Flavour,
    repair::{
        Job, boxes, clips, depth, guess, matroska,
        sample::{self, Sample},
        scan::Shape,
        sound,
    },
};

/// Recognise a stream by its packets.
fn describe(
    input: &mut Input,
    lost: &mut Lost,
    job: &Job,
    decision: &mut depth::State,
) -> Option<()> {
    let data = preview::payload(input, lost)?;
    if let Some(t) = pictures::describe(&data, job, decision) {
        lost.track = t;
        return Some(());
    }
    if let Some(mut t) = guess_stream(&data) {
        if matches!(t.codec, Codec::Mpa | Codec::Dolby) {
            set_duration(lost, &mut t, &data)?;
        }
        lost.track = t;
        return Some(());
    }
    infer_audio(input, lost)
}
fn guess_stream(data: &[Vec<u8>]) -> Option<Track> {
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
    let t = data.iter().find_map(guess)?;
    most(&|b| same(&t.codec, b)).then_some(t)
}
fn set_duration(lost: &mut Lost, t: &mut Track, data: &[Vec<u8>]) -> Option<()> {
    let mut splitter = frames::Splitter::new(&t.codec, false);
    for b in data {
        splitter.push(b)?
    }
    splitter.finish(t)?;
    let all: u64 = lost.list.iter().map(|r| r.end - r.start).sum();
    let known: usize = data.iter().map(Vec::len).sum();
    let length: f64 = t.packets.drain(..).map(|p| p.length as f64).sum();
    lost.seconds = length * all as f64 / known.max(1) as f64;
    Some(())
}
fn infer_audio(input: &mut Input, lost: &mut Lost) -> Option<()> {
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
        t.fps = *f.rates.get(lost.id)?;
        let Some(mut v) = clips::Viewer::new(&t) else {
            continue;
        };
        if viewable(input, &mut v, lost)? {
            lost.track = t;
            lost.form = form.to_vec();
            return Some(());
        }
    }
    None
}
fn viewable(input: &mut Input, v: &mut clips::Viewer, lost: &Lost) -> Option<bool> {
    for r in lost.list.iter().take(600) {
        index::active()?;
        let b = input.get(r.start, (r.end - r.start) as usize)?;
        if v.intact(b) {
            return Some(true);
        }
    }
    Some(false)
}
/// Make a header from the packets alone.
pub(super) fn invent(
    input: &mut Input,
    shape: Shape,
    partial_headers: &[Front],
    job: &Job<'_>,
) -> Option<Front> {
    let mut tracks = vec![];
    let mut inferred = vec![];
    for mut s in streams(input, shape)? {
        index::active()?;
        let mut decision = job.depth.fresh();
        if borrow(input, &mut s, partial_headers).is_none()
            && describe(input, &mut s, job, &mut decision).is_none()
        {
            continue;
        }
        if s.track.codec == Codec::Hevc {
            inferred.push((s.id, decision))
        }
        tracks.push(s)
    }
    if tracks.is_empty() {
        return None;
    }
    pictures::dimensions(input, &mut tracks)?;
    let mut front = container_header(input, shape, &mut tracks)?;
    front.inferred = inferred;
    Some(front)
}
fn container_header(input: &mut Input, shape: Shape, tracks: &mut [Lost]) -> Option<Front> {
    Some(match shape {
        Shape::Matroska => mkv_front(input, tracks)?,
        Shape::Flash => flash_front(tracks),
        _ => avi_front(tracks)?,
    })
}
fn mkv_front(input: &mut Input, tracks: &[Lost]) -> Option<Front> {
    let mut raw = vec![];
    for s in tracks {
        let r = s.list.first()?;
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
fn flash_front(tracks: &[Lost]) -> Front {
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
    Front {
        bytes,
        ..Front::default()
    }
}
fn avi_front(tracks: &mut [Lost]) -> Option<Front> {
    pace(tracks);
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
fn durations(s: &Lost) -> Vec<(usize, f64)> {
    let bytes: u64 = s.list.iter().map(|r| r.end - r.start).sum();
    match &s.track.pcm {
        Some(f) => {
            let frames = bytes as f64 / f.stride as f64;
            [48000, 44100, 32000]
                .map(|r| (r, frames / r as f64))
                .to_vec()
        }
        None => vec![(s.track.rate, s.seconds)],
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
    let lengths = durations(&tracks[a]);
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
fn head(kind: &[u8; 4], four: [u8; 4], timing: (usize, usize), size: usize) -> Vec<u8> {
    let (scale, rate) = timing;
    let mut b = [&kind[..], &four, &[0; 12]].concat();
    for v in [scale, rate, 0, 0, 0, 0, size, 0, 0] {
        b.extend((v as u32).to_le_bytes())
    }
    b
}

fn video_tag(s: &Lost) -> [u8; 4] {
    match s.track.codec {
        _ if s.form.len() >= 40 => s.form[16..20].try_into().unwrap(),
        Codec::Avc => *b"H264",
        Codec::Hevc => *b"HEVC",
        Codec::Mpeg => *b"mpg2",
        Codec::Vp8 => *b"VP80",
        Codec::Vp9 => *b"VP90",
        Codec::Av1 => *b"AV01",
        Codec::Mpeg4(_) => *b"XVID",
        _ => *b"MJPG",
    }
}
fn video_description(s: &Lost) -> (Vec<u8>, Vec<u8>) {
    let t = &s.track;
    let four = video_tag(s);
    let scale = if t.fps.fract() > 0. { 1001 } else { 1000 };
    let rate = (t.fps * scale as f64).round() as usize;
    let form = match s.form.is_empty() {
        true => matroska::bitmap(four, t.size, 24, &t.private),
        false => s.form.clone(),
    };
    (head(b"vids", four, (scale, rate), 0), form)
}
fn audio_tag(codec: &Codec) -> usize {
    match codec {
        Codec::Pcm => 1,
        Codec::Dolby => 0x2000,
        Codec::Aac => 0xff,
        _ => 0x55,
    }
}
/// The two headers of a stream in an AVI file.
fn stream(s: &Lost) -> (Vec<u8>, Vec<u8>) {
    let t = &s.track;
    let word = |v: usize| (v as u32).to_le_bytes();
    let half = |v: usize| (v as u16).to_le_bytes();
    if t.codec.video() {
        return video_description(s);
    }
    let kind = audio_tag(&t.codec);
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
        head(b"auds", [0; 4], (1024, t.rate), 0)
    } else {
        head(b"auds", [0; 4], (stride, average), stride)
    };
    (head, form)
}
