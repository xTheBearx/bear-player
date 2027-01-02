// Playback of any container described by `demux`. Only packet positions and
// times stay in memory. Pictures and sound have independent cursors. Parts
// of a file that are missing or damaged are passed over: the last picture
// stays, the sound is silent, and decoding goes on at the next key picture.
use crate::system::MediaFile as File;
mod audio;
mod gaps;
mod tracks;
mod video;
use crate::{
    Media,
    binary::LIMIT,
    codec::{Drawn, Picture, Pixels, Shot, Sound},
    demux::{self, Codec, Holes, Input, Layout, Track},
    dvd,
    hardware::Session,
    index,
    inspection::FrameInfo,
    network,
    pool::{self, Crew, Ticket},
    surround::Pcm,
    text,
    timing::Timeline,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
    sync::Arc,
};
/// Rank of packets which show nothing at a time of their own.
const NONE: u32 = u32::MAX;
/// How often a card may fail before it is left alone.
const REFUSALS: usize = 3;
pub(crate) mod quick;
type Waiting = (crate::codec::Queued, Option<usize>, Option<Arc<FrameInfo>>);
struct View {
    track: usize,
    decoder: Picture,
    /// Place of each packet in display order, and the packet at each place.
    ranks: Vec<u32>,
    places: Vec<u32>,
    keys: Vec<u32>,
    lost: Vec<bool>,
    cursor: usize,
    /// Packets being decoded by other threads, from the cursor on.
    flights: VecDeque<Flight>,
    crew: Crew,
    /// The key packet where decoding began.
    entry: usize,
    /// The next packet to start with.
    next: usize,
    /// Packets to decode one by one, after damage.
    careful: usize,
    /// How damage is dealt with in the packets under way.
    recovery: bool,
    /// Descriptions applied so far.
    applied: usize,
    started: bool,
    shown: Option<usize>,
    pending: BTreeMap<usize, Waiting>,
    /// The card that decodes, if it does so now.
    card: Option<Session>,
    /// How often it could not.
    refusals: usize,
    /// It cannot decode the packet at the cursor.
    fallen: bool,
    /// The processor decodes up to the next jump.
    resting: bool,
    /// Places whose packets gave no picture.
    failed: BTreeSet<usize>,
}
/// A packet that is being decoded.
struct Flight {
    packet: usize,
    bytes: usize,
    shot: Ticket<Shot>,
    /// The decoder and the count of descriptions before it.
    before: Picture,
    applied: usize,
    /// The picture size and colours before it, which headers may set.
    size: (usize, usize),
    signal: crate::color::Signal,
}
struct Ear {
    track: usize,
    decoder: Sound,
    /// First output sample and count of each packet.
    starts: Vec<i64>,
    counts: Vec<u32>,
    cursor: usize,
    total: usize,
}
pub(super) struct Movie {
    input: Input,
    layout: Layout,
    video: Option<View>,
    audio: Option<Ear>,
    tracks: usize,
    captions: Vec<Vec<text::Cue>>,
    languages: Vec<String>,
    chapters: Vec<(f64, String)>,
    /// Damage found by the parser is no reason to stop.
    tolerant: bool,
    missing: Vec<(f64, f64)>,
    notice: Option<String>,
    /// The time in the file that counts as the beginning.
    origin: f64,
    /// Only a part of the file is known so far.
    quick: Option<quick::Quick>,
}
impl View {
    fn retry_start(&self, ok: bool, recovery: bool) -> bool {
        (!ok || self.failed.contains(&0)) && (recovery || self.places.len() > 1)
    }
}
/// Fill in unknown times from the ones before.
fn times(t: &Track, fps: f64) -> Vec<f64> {
    let mut next = 0.;
    t.packets
        .iter()
        .map(|p| {
            let time = if p.time.is_finite() { p.time } else { next };
            next = time
                + if p.length > 0. {
                    p.length as f64
                } else if fps > 0. && t.codec.video() {
                    1. / fps
                } else {
                    0.
                };
            time
        })
        .collect()
}
/// Packets that cannot be decoded because they or their references are gone.
fn lost(t: &Track, times: &[f64], holes: &Holes) -> Vec<bool> {
    let absent = |i: usize| t.joined.is_none() && holes.hit(t.packets[i].range());
    let last = (0..t.packets.len())
        .rev()
        .find(|&i| t.packets[i].key && !absent(i));
    let Some(last) = last else {
        return (0..t.packets.len()).map(absent).collect();
    };
    mark_lost(t, times, last, absent)
}

fn mark_lost(t: &Track, times: &[f64], last: usize, absent: impl Fn(usize) -> bool) -> Vec<bool> {
    // H.264 to H.266 may also begin with gradually refreshed pictures.
    let mut waiting = !matches!(t.codec, Codec::Avc | Codec::Hevc | Codec::Vvc);
    // Pictures shown before a key picture but stored after it may need
    // pictures of the missing part.
    let mut lead = None;
    let mut out = vec![];
    for (i, p) in t.packets.iter().enumerate() {
        let gone = if absent(i) {
            waiting = true;
            true
        } else if p.key {
            lead = (waiting && i > 0 || p.broken).then_some(times[i]);
            waiting = false;
            false
        } else if (p.broken || waiting) && i < last {
            waiting = true;
            true
        } else {
            waiting = false;
            lead.is_some_and(|t| times[i] < t)
        };
        out.push(gone)
    }
    out
}
/// Average rate of regular steps between sorted times.
fn pace(starts: &[f64]) -> Option<f64> {
    let mut steps: Vec<f64> = starts.windows(2).map(|w| w[1] - w[0]).collect();
    if steps.is_empty() {
        return None;
    }
    steps.sort_by(f64::total_cmp);
    let middle = steps[steps.len() / 2];
    let regular: Vec<f64> = steps
        .into_iter()
        .filter(|s| (middle * 0.5..=middle * 1.5).contains(s))
        .collect();
    let fps = regular.len() as f64 / regular.iter().sum::<f64>();
    (0.001..=1000.).contains(&fps).then_some(fps)
}
impl Movie {
    pub fn open(path: &Path, selected: usize) -> Result<Option<Media>, String> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let (name, partial) = whole_name(&name);
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let mut chapters = vec![];
        let source: Box<dyn demux::Source> = if ext == "ifo" || ext == "dvd" {
            let (disc, c) = dvd::Disc::open(path).ok_or("Could not read this DVD title")?;
            chapters = c;
            Box::new(disc)
        } else {
            Box::new(File::open(path).map_err(|e| e.to_string())?)
        };
        let input = Input::new(source).ok_or("Could not read the file")?;
        let disc = !chapters.is_empty();
        let mut m = Media::default();
        let Some(mut a) = Self::read(&mut m, input, (name, partial), (selected, None))? else {
            return Ok(None);
        };
        if disc {
            // Chapters of a disc count pictures from the start of the title.
            a.chapters = chapters
        }
        Self::ready(m, a).map(Some)
    }
    fn ready(mut m: Media, mut a: Self) -> Result<Media, String> {
        a.begin(&mut m)?;
        if let Some(v) = &a.video {
            let t = &a.layout.tracks[v.track];
            let mut heads = vec![];
            let key = t.packets.iter().skip(3).find(|p| p.key);
            for p in t.packets.iter().take(3).chain(key) {
                heads.push(crate::details::read(&mut a.input, t, p))
            }
            m.pixel = crate::shape::pixel(t, &heads, [m.w, m.h])
        }
        m.movie = Some(Box::new(a));
        Ok(m)
    }
    fn read(
        m: &mut Media,
        mut input: Input,

        (name, partial): (&str, bool),
        (selected, origin): (usize, Option<f64>),
    ) -> Result<Option<Self>, String> {
        let Some(mut layout) = demux::open(&mut input, name, partial)? else {
            return Ok(None);
        };
        layout.origin = origin.or(layout.origin);
        for t in &mut layout.tracks {
            demux::frames::unshown(&mut input, t)
                .and_then(|_| demux::frames::lead(&mut input, t))
                .and_then(|_| demux::frames::reorder(&mut input, t))
                .ok_or("Open cancelled")?
        }
        Self::new(m, input, layout, selected).map(Some)
    }
    pub fn describe(&mut self, out: &mut crate::details::Details, m: &Media) {
        // The length needs the media with its movie, which is taken apart here.
        let length = self.duration(m);
        crate::details::layout(
            out,
            (&mut self.input, &self.layout),
            Some((m, length)),
            &self.missing,
        )
    }
    /// Decode the first picture and sound.
    fn begin(&mut self, m: &mut Media) -> Result<(), String> {
        if self.audio.is_some() && self.sound(m, 0).is_none() {
            index::active().ok_or("Open cancelled")?;
            return Err("The sound in this file is damaged".into());
        }

        let Some(track) = self.video.as_ref().map(|v| v.track) else {
            return Ok(());
        };
        if !self.first_picture(m)? || m.frames.is_empty() {
            index::active().ok_or("Open cancelled")?;
            if self.layout.holes.hit(0..1) {
                return Err(demux::START.into());
            }
            return Err(format!(
                "The {} video in this file is damaged or uses an unsupported feature",
                self.layout.tracks[track].codec.name()
            ));
        }
        Ok(())
    }

    fn first_picture(&mut self, m: &mut Media) -> Result<bool, String> {
        let Some(v) = &mut self.video else {
            return Ok(false);
        };
        let t = &self.layout.tracks[v.track];
        let blank = m.w == 0;
        let mut ok = v.show(m, &mut self.input, t, 0).is_some() && m.w > 0 && m.h > 0;
        if v.retry_start(ok, m.recovery) {
            let recovery = std::mem::replace(&mut m.recovery, true);
            if v.recover_start(m, &mut self.input, t, blank && !ok)? {
                self.tolerant = true;
                ok = true;
            }
            m.recovery = recovery | (self.tolerant && ok);
            if ok {
                v.shown = None
            }
        }

        Ok(ok)
    }
    /// Decode a whole file from memory.
    pub fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
        let input = Input::new(Box::new(std::io::Cursor::new(b.to_vec())))?;
        let mut a = Self::read(m, input, ("", false), (0, None)).ok()??;
        if let Some(e) = &a.audio {
            if e.total > LIMIT / 8 {
                return None;
            }
            let mut all = Pcm::with_capacity(e.total);
            while all.len() < a.audio.as_ref()?.total {
                a.sound(m, all.len())?;
                all.append(&mut m.samples)
            }
            m.samples = all;
            m.origin = 0
        }
        if let Some(v) = &mut a.video {
            let t = &a.layout.tracks[v.track];
            let mut all: Vec<Vec<u8>> = vec![];
            for i in 0..v.places.len() {
                v.show(m, &mut a.input, t, i)?;
                if (all.len() + 1) * m.frames[0].len() > LIMIT {
                    return None;
                }
                all.push(m.frames[0].clone())
            }
            m.frames = all
        }
        Some(())
    }
    /// The graphics card that decodes the video now, if one does.
    pub fn device(&self) -> Option<String> {
        self.video.as_ref()?.card.as_ref()?.device()
    }
    pub fn frame_count(&self) -> usize {
        self.video.as_ref().map_or(0, |v| v.places.len())
    }
    pub fn duration(&self, m: &Media) -> f64 {
        let sound = self.audio.as_ref().map_or(0., |a| a.total as f64);
        let known = (sound / m.rate as f64).max(m.timeline.duration(self.frame_count(), m.fps));
        if let Some(q) = &self.quick {
            q.duration(known)
        } else if self.tolerant {
            known.max(self.layout.duration)
        } else {
            known
        }
    }
    fn sound(&mut self, m: &mut Media, n: usize) -> Option<()> {
        let Some(a) = &mut self.audio else {
            m.samples.clear();
            return Some(());
        };
        if n >= a.total {
            return Some(());
        }
        let t = &self.layout.tracks[a.track];
        a.load(m, &mut self.input, t, (n, 12288))
    }
}
/// The name a file will have when its download is complete, and whether its
/// present name says that it is not.
pub(crate) fn whole_name(name: &str) -> (&str, bool) {
    let mut name = name;
    let mut partial = false;
    while let Some((stem, end)) = name.rsplit_once('.')
        && [
            "part",
            "partial",
            "crdownload",
            "download",
            "opdownload",
            "!qb",
            "!ut",
            "bc!",
            "incomplete",
            "aria2",
            "tmp",
            "ytdl",
        ]
        .contains(&&*end.to_ascii_lowercase())
    {
        name = stem;
        partial = true
    }
    (name, partial)
}
impl Media {
    pub(super) fn movie_update(&mut self, n: usize, video: bool) -> Result<(), String> {
        let Some(mut a) = self.movie.take() else {
            return Ok(());
        };
        let ok = if !video {
            a.sound(self, n)
        } else if let Some(v) = &mut a.video {
            let n = n.min(v.places.len() - 1);
            let track = &a.layout.tracks[v.track];
            let result = v.show(self, &mut a.input, track, n);
            if !self.capture_info {
                // Old in-flight jobs may have started before the toggle.
                self.info = None;
            }
            if result.is_some() && n == 0 && self.recovery {
                v.prime_next(self, &mut a.input, track);
            }
            result
        } else {
            Some(())
        };
        self.movie = Some(a);
        ok.ok_or_else(|| "Unsupported or damaged movie packet".into())
    }
    /// Count available audio tracks, including stereo or surround audio held
    /// directly in the sample buffer.
    pub fn audio_tracks(&self) -> usize {
        self.movie
            .as_ref()
            .map_or(0, |m| m.tracks)
            .max(usize::from(!self.samples.is_empty()))
    }
    /// Borrow the language labels in subtitle track order. Individual labels
    /// may be empty.
    pub fn languages(&self) -> &[String] {
        self.movie.as_ref().map_or(&[], |m| m.languages.as_slice())
    }
    /// Remove and return embedded font attachments as owned byte buffers.
    /// Repeated calls return an empty list until new attachments are loaded.
    pub fn take_fonts(&mut self) -> Vec<Vec<u8>> {
        self.movie
            .as_mut()
            .map_or_else(Vec::new, |m| std::mem::take(&mut m.layout.fonts))
    }
    /// Borrow chapter start times in seconds and their titles, or an empty
    /// slice when none are available.
    pub fn chapters(&self) -> &[(f64, String)] {
        self.movie.as_ref().map_or(&[], |m| m.chapters.as_slice())
    }
    /// Borrow embedded text tracks, each containing its own sequence of
    /// subtitle cues.
    pub fn subtitle_tracks(&self) -> &[Vec<text::Cue>] {
        self.movie.as_ref().map_or(&[], |m| m.captions.as_slice())
    }
    /// Time ranges in seconds for which a partly downloaded or damaged file
    /// has no pictures.
    pub fn missing(&self) -> &[(f64, f64)] {
        self.movie.as_ref().map_or(&[], |m| m.missing.as_slice())
    }
    /// Width of a pixel over its height.
    pub fn pixel(&self) -> f64 {
        if self.pixel > 0. { self.pixel } else { 1. }
    }
    /// Quarter turns to the right for display.
    pub fn turns(&self) -> usize {
        let video = self
            .movie
            .as_ref()
            .and_then(|a| Some((a, a.video.as_ref()?)));
        let angle = video.map_or(0, |(a, v)| a.layout.tracks[v.track].rotation);
        (angle.rem_euclid(360) as usize + 45) / 90 % 4
    }
    /// Why part of the file does not play, if so.
    pub fn notice(&self) -> Option<&str> {
        self.movie.as_ref()?.notice.as_deref()
    }
    /// Open a local or network source at a zero-based audio track. This can
    /// start a transfer. Returns a message if opening the source or selecting
    /// the track fails.
    pub fn playback_track(path: &Path, index: usize) -> Result<Self, String> {
        if network::remote(path) {
            return network::open(path, index);
        }
        if index == 0 {
            Self::playback(path)
        } else {
            Movie::open(path, index)?.ok_or_else(|| "Could not open audio track".to_owned())
        }
    }
}

#[cfg(test)]
mod tests;
