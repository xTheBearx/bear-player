// Reconstruct video descriptions for packets that lost their container header.
use super::{
    formats::{part_2, record, split},
    headers::{Front, shows},
    input::Stretch,
    segments::Clip,
    streams::Lost,
};
use crate::{
    demux::{Codec, Input, Track, frames, number},
    repair::{
        Job, clips, depth, guess,
        sample::{self, Sample},
    },
};

fn lengths(codec: &Codec, b: &[u8]) -> bool {
    let mut at = 0;
    let mut picture = false;
    while at < b.len() && frames::plausible(codec, &b[at..]) {
        picture |= frames::slice(codec, &b[at..]);
        at += 4 + number(&b[at..at + 4]) as usize
    }
    at == b.len() && picture
}

pub(super) fn format(data: &[Vec<u8>]) -> Option<(Codec, usize)> {
    let most = |test: &dyn Fn(&[u8]) -> bool| {
        data.iter().filter(|b| test(b)).count() * 10 > data.len() * 8
    };
    for c in [Codec::Avc, Codec::Hevc] {
        if most(&|b| lengths(&c, b)) {
            return Some((c, 4));
        }
    }
    let codes = |b: &[u8]| matches!(b, [0, 0, 1, ..] | [0, 0, 0, 1, ..]);
    if !most(&codes) {
        return None;
    }
    // Codes above those of slices belong to MPEG-2.
    let mpeg = |b: &[u8]| {
        let mut list = b.windows(4).filter(|w| w[..3] == [0, 0, 1]);
        list.next().is_some_and(|w| matches!(w[3], 0 | 0xb3 | 0xb8))
    };
    if most(&mpeg) {
        return Some((Codec::Mpeg, 0));
    }
    let hevc = |b: &[u8]| {
        let mut list = crate::hevc::units(b).filter(|u| u.len() > 5);
        list.next().is_some_and(|u| u[0] & 129 == 0 && u[1] == 1)
    };
    Some((if most(&hevc) { Codec::Hevc } else { Codec::Avc }, 0))
}

fn settings(
    t: &Track,
    sample: Sample,
    job: &Job,
    decision: &mut depth::State,
) -> Option<Vec<Vec<u8>>> {
    if sample.fits(t) {
        return Some(sample.sets);
    }
    let samples = std::slice::from_ref(&sample);
    let v = guess::video(&t.codec, samples, &job.map.notes, job.report)?;
    match v.inferred {
        Some(plan) => {
            (job.report)("Checking HEVC bit depth…".into());
            decision.select(*plan, &sample, &job.map).ok()
        }
        None => Some(v.sets),
    }
}

pub(super) fn describe(
    data: &[Vec<u8>],
    job: &Job<'_>,
    decision: &mut depth::State,
) -> Option<Track> {
    if let Some(t) = part_2(data) {
        return Some(t);
    }
    let (codec, nal) = format(data)?;
    if codec == Codec::Mpeg {
        return Some(Track::new(codec, ""));
    }
    let sample = Sample::of(&codec, data.iter().flat_map(|b| split(b, nal)));
    let mut t = Track::new(codec, "");
    t.nal = nal;
    let sets = settings(&t, sample, job, decision)?;
    t.private = match nal {
        0 => sets
            .iter()
            .flat_map(|s| [&[0, 0, 0, 1], &s[..]].concat())
            .collect(),
        _ => record(&t.codec, &sets)?,
    };
    Some(t)
}

pub(super) fn dimensions(input: &mut Input, tracks: &mut [Lost]) -> Option<()> {
    for s in tracks {
        let t = &mut s.track;
        if !t.codec.video() || t.size[0] != 0 {
            continue;
        }
        let Some(mut v) = clips::Viewer::new(t) else {
            continue;
        };
        for r in s.list.iter().take(300) {
            let data = input.get(r.start, (r.end - r.start) as usize)?;
            v.intact(data);
            if let Some(size) = sample::size(&t.codec, data) {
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
    Some(())
}

/// Count only pictures that match the dimensions. A neighboring recording
/// cannot establish HEVC depth for a manual or dual-output repair.
pub(super) fn duration(s: &Stretch, front: &Front, allow_hevc: bool) -> f64 {
    let mut tracks = s.layout.tracks.iter();
    let video = tracks.find(|t| shows(t) && !t.packets.is_empty());
    if video.is_none() && !front.raw.is_empty() {
        return 0.;
    }
    if !allow_hevc && video.is_some_and(|t| t.codec == Codec::Hevc) {
        return 0.;
    }
    let own = video.map_or([0; 2], |t| t.size);
    let near = |c: &&Clip| {
        let mut pairs = own.iter().zip(c.size);
        own[0] == 0 || pairs.all(|(a, b)| a.abs_diff(b) <= 16)
    };
    s.clips.iter().filter(near).map(|c| c.length).sum()
}
