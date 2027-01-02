//! Choose playable tracks and align video, audio, captions and chapters to one origin.
use super::*;

fn video_index(layout: &Layout) -> Option<usize> {
    // A single picture beside sound is a cover rather than a film.
    let candidates = layout.tracks.iter().enumerate();
    candidates
        .filter(|(_, t)| t.codec.video() && !t.packets.is_empty())
        .min_by_key(|(_, t)| t.packets.len() == 1)
        .map(|v| v.0)
}

fn unsupported(layout: &Layout, video: bool) -> Option<String> {
    let track = layout.tracks.iter().find(|t| {
        matches!(&t.codec, Codec::Other(_)) && if video { t.size[0] > 0 } else { t.channels > 0 }
    })?;
    let part = if video { "video" } else { "sound" };
    Some(format!(
        "This file's {part} is {}, which cannot be decoded",
        track.codec.name()
    ))
}

fn select_video(
    m: &mut Media,
    input: &mut Input,
    layout: &Layout,
    notice: &mut Option<String>,
) -> Result<(Option<View>, Vec<f64>), String> {
    let Some(i) = video_index(layout) else {
        *notice = unsupported(layout, true);
        return Ok((None, Vec::new()));
    };
    if let Some((view, starts)) = View::new(m, input, layout, i) {
        return Ok((Some(view), starts));
    }
    index::active().ok_or("Open cancelled")?;
    *notice = Some(format!(
        "The {} video in this file is damaged",
        layout.tracks[i].codec.name()
    ));

    Ok((None, Vec::new()))
}

fn sound_indices(layout: &Layout) -> Vec<usize> {
    (0..layout.tracks.len())
        .filter(|&i| layout.tracks[i].codec.audio() && !layout.tracks[i].packets.is_empty())
        .collect()
}

fn select_audio(
    m: &mut Media,
    input: &mut Input,
    (layout, selected): (&Layout, usize),
    notice: &mut Option<String>,
) -> Result<(Option<Ear>, usize), String> {
    let sounds = sound_indices(layout);
    if selected >= sounds.len().max(1) {
        return Err("Could not open audio track".into());
    }
    let mut audio = None;
    if let Some(&i) = sounds.get(selected) {
        if let Some((e, rate)) = Ear::new(input, &layout.tracks[i], i, layout.open) {
            m.rate = rate as u32;
            audio = Some(e);
        } else {
            index::active().ok_or("Open cancelled")?;
            notice.get_or_insert(format!(
                "The {} sound in this file cannot be decoded",
                layout.tracks[i].codec.name()
            ));
        }
    } else if let Some(message) = unsupported(layout, false) {
        notice.get_or_insert(message);
    }

    Ok((audio, sounds.len()))
}

fn origin(layout: &Layout, video: Option<&View>, audio: Option<&Ear>, starts: &[f64]) -> f64 {
    // Everything counts from the first picture or sound.
    let begin = audio.and_then(|a| {
        let t = &layout.tracks[a.track];
        let mut heard = t.packets.iter().zip(&a.counts);
        let first = heard.find(|(p, n)| p.time.is_finite() && **n > 0)?.0;
        Some(first.time + t.skip)
    });
    layout.origin.unwrap_or_else(|| {
        let mut picture = starts.first().copied();
        if let Some(v) = video.filter(|_| layout.damaged) {
            // The first picture counts even if it cannot be shown.
            let first = layout.tracks[v.track].packets.iter().take(32);
            let first = first.map(|p| p.time).fold(f64::NAN, f64::min);
            picture = picture.map(|t| t.min(first))
        }
        match (picture, begin) {
            (Some(v), Some(a)) if layout.lead => v.min(a),
            (Some(v), _) => v,
            (_, a) => a.unwrap_or(0.),
        }
    })
}

fn timeline(t: &Track, v: &View, mut starts: Vec<f64>, (origin, fps): (f64, f64)) -> Timeline {
    for s in &mut starts {
        *s = (*s - origin).max(0.)
    }
    for i in 1..starts.len() {
        starts[i] = starts[i].max(starts[i - 1] + 1e-5)
    }
    let last = &t.packets[*v.places.last().unwrap_or(&0) as usize];
    let tail = Some(last.length as f64).filter(|&l| l > 0. && l < 10.);
    let end = starts.last().unwrap_or(&0.) + tail.unwrap_or(1. / fps);
    Timeline::new(starts, end)
}

struct Selected {
    audio: Option<Ear>,
    video: Option<View>,
    tracks: usize,
    origin: f64,
    notice: Option<String>,
}

fn select(
    m: &mut Media,
    input: &mut Input,
    layout: &Layout,
    selected: usize,
) -> Result<Selected, String> {
    let mut notice = None;
    let (video, starts) = select_video(m, input, layout, &mut notice)?;
    let (mut audio, tracks) = select_audio(m, input, (layout, selected), &mut notice)?;
    if video.is_none() && audio.is_none() {
        return Err(notice.unwrap_or_else(|| "The file has no playable track".into()));
    }
    let origin = origin(layout, video.as_ref(), audio.as_ref(), &starts);
    if let Some(a) = &mut audio {
        a.place(&layout.tracks[a.track], origin, m.rate as usize);
        if a.total == 0 {
            audio = None
        }
    }
    if let Some(v) = &video {
        m.timeline = timeline(&layout.tracks[v.track], v, starts, (origin, m.fps));
    }
    Ok(Selected {
        audio,
        video,
        tracks,
        origin,
        notice,
    })
}

impl Movie {
    pub(super) fn new(
        m: &mut Media,
        mut input: Input,
        layout: Layout,
        selected: usize,
    ) -> Result<Self, String> {
        let tolerant = layout.damaged || layout.holes.any();
        m.recovery |= tolerant;
        // Library callers such as the inspector example expect picture data.
        m.capture_info = true;

        let chosen = select(m, &mut input, &layout, selected)?;
        let mut movie = Self {
            input,
            layout,
            video: chosen.video,
            audio: chosen.audio,
            tracks: chosen.tracks,
            captions: vec![],
            languages: vec![],
            chapters: vec![],
            tolerant,
            missing: vec![],
            notice: chosen.notice,
            origin: chosen.origin,
            quick: None,
        };
        movie.align_metadata(m);
        Ok(movie)
    }

    fn align_metadata(&mut self, m: &Media) {
        let origin = self.origin;
        for t in self.layout.tracks.iter_mut().filter(|t| t.codec.text()) {
            let mut cues = std::mem::take(&mut t.cues);
            for c in &mut cues {
                c.0 -= origin;
                c.1 -= origin
            }
            self.captions.push(cues);
            self.languages.push(t.language.clone())
        }
        self.chapters = std::mem::take(&mut self.layout.chapters);
        for c in &mut self.chapters {
            c.0 = (c.0 - origin).max(0.)
        }
        if self.tolerant {
            self.missing = self.gaps(m);
        }
    }
}

#[test]
fn video_selection_prefers_the_first_movie_over_cover_art() {
    let mut layout = Layout::new("test");
    for count in [0, 1, 2, 3] {
        let mut track = Track::new(Codec::Avc, "");
        for i in 0..count {
            track.packets.push(demux::Packet::new(i, 1, i as f64));
        }
        layout.tracks.push(track);
    }
    assert_eq!(video_index(&layout), Some(2));
    layout.tracks.truncate(2);
    assert_eq!(video_index(&layout), Some(1));
    layout.tracks.truncate(1);
    assert_eq!(video_index(&layout), None);
}
