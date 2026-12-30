// Start of a Matroska file without reading all of it first. Only the packets
// around the place that plays are known at the beginning. They follow each
// other in the same order as in the whole file, so the complete list can take
// their place later without anybody noticing.
use super::*;
use crate::demux::mkv::{Head, Reader};
use std::{
    path::PathBuf,
    sync::{
        atomic::AtomicBool,
        mpsc::{self, Receiver, TryRecvError},
    },
};
/// Smaller files are read at once.
const LEAST: u64 = 16 << 20;
/// So many pictures at the end of a part may still change places with others.
const MARGIN: usize = 32;
/// Samples that are decoded at a time, and those of some packets more.
const SOUND: usize = 4096 + 12288 + 16384;
pub(super) struct Quick {
    head: Head,
    reader: Reader,
    /// The part does not begin where the file does.
    inside: bool,
    /// The part reaches the end of the file.
    done: bool,
    /// The captions have changed since they were asked for.
    fresh: bool,
    duration: f64,
    path: PathBuf,
    selected: usize,
    /// The same file with all of its packets.
    whole: Option<Receiver<Box<Media>>>,
    stop: Arc<AtomicBool>,
}
impl Quick {
    /// The length of the file, of which that much is known.
    pub fn duration(&self, known: f64) -> f64 {
        if self.done {
            known
        } else {
            known.max(self.duration)
        }
    }
}
/// What is known only after all of a file has been read.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Facts {
    pub duration: f64,
    pub tracks: usize,
    pub captions: Vec<Vec<text::Cue>>,
    pub languages: Vec<String>,
    pub chapters: Vec<(f64, String)>,
    pub fonts: Vec<Vec<u8>>,
    pub missing: Vec<(f64, f64)>,
    pub notice: Option<String>,
    pub details: crate::Details,
}
/// The packets that the reader has met, ready for playback.
fn part(input: &mut Input, q: &Reader, inside: bool, done: bool) -> Option<Layout> {
    let mut layout = q.clone().finish()?;
    layout.open = !done;
    for t in &mut layout.tracks {
        if inside && t.codec.video() {
            // Nothing can be made of what comes before a key picture.
            let n = t.packets.iter().take_while(|p| !p.key).count();
            t.packets.drain(..n);
        }
        demux::frames::unshown(input, t)?;
        demux::frames::lead(input, t)?
    }
    Some(layout)
}
fn nothing() -> Input {
    Input::new(Box::new(std::io::Cursor::new(vec![]))).unwrap()
}
impl Movie {
    /// Open a file by its first seconds. None if that is not possible.
    fn quick(path: &Path, selected: usize, least: u64) -> Option<Media> {
        // A download may have gaps.
        if whole_name(&path.file_name()?.to_string_lossy()).1 {
            return None;
        }
        let mut input = Input::new(Box::new(File::open(path).ok()?))?;
        if input.len < least
            || !input.peek(0, 4).starts_with(&[26, 69, 223, 163])
            || Holes::scan(&mut input, false)?.any()
        {
            return None;
        }
        let head = Head::read(&mut input)?;
        input.read_ahead();
        let fits = |c: &Codec| {
            matches!(
                c,
                Codec::Avc | Codec::Hevc | Codec::Vvc | Codec::Vp8 | Codec::Vp9 | Codec::Av1
            )
        };
        if !head
            .tracks()
            .iter()
            .all(|t| !t.codec.video() || fits(&t.codec))
        {
            return None;
        }
        let mut reader = head.first();
        let mut begin = None;
        while begin.is_none_or(|t| reader.last() < t + 3.) {
            if !reader.step(&mut input)? {
                return None;
            }
            begin.get_or_insert(reader.last());
        }
        if reader.damaged() {
            return None;
        }
        let layout = part(&mut input, &reader, false, false)?;
        // Sound that begins later would be taken for missing.
        let mut played = layout.tracks.iter().filter(|t| !t.codec.text());
        if played.any(|t| t.packets.is_empty()) {
            return None;
        }
        let mut m = Media::default();
        let mut a = Self::new(&mut m, input, layout, selected).ok()?;
        a.video.as_ref()?;
        a.quick = Some(Quick {
            duration: head.duration() - a.origin,
            head,
            reader,
            inside: false,
            done: false,
            fresh: false,
            path: path.into(),
            selected,
            whole: None,
            stop: Arc::default(),
        });
        Self::ready(m, a).ok()
    }
    /// All of the file, for one that was opened by a part.
    fn whole(path: &Path, selected: usize, origin: f64, gentle: bool) -> Result<Media, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let mut input = Input::new(Box::new(file)).ok_or("Could not read the file")?;
        if gentle {
            input.be_gentle()
        }
        let mut m = Media::default();
        let a = Self::read(&mut m, input, "", Some(origin), false, selected)?;
        Self::ready(m, a.ok_or("Not a film")?)
    }
    /// Go on with other packets. Returns how many places the pictures have
    /// moved, or nothing if they do not fit.
    fn adopt(&mut self, m: &mut Media, mut new: Self, other: Media, seek: bool) -> Option<isize> {
        let (Some(v), Some(mut n)) = (&mut self.video, new.video.take()) else {
            return None;
        };
        let track = |a: &Option<Ear>| a.as_ref().map(|a| a.track);
        let sound = track(&self.audio);
        if v.track != n.track || new.audio.is_some() && track(&new.audio) != sound {
            return None;
        }
        // Where the known packets are among the new ones.
        let place = |track: usize| {
            let old = &self.layout.tracks[track].packets;
            let new = &new.layout.tracks[track].packets;
            let first = old.first()?.pos;
            let at = new.partition_point(|p| p.pos < first);
            let same = new.len() >= at + old.len()
                && old.iter().zip(&new[at..]).all(|(a, b)| a.pos == b.pos);
            same.then_some(at)
        };
        let known = v.ranks.iter().enumerate();
        let safe = v.places.len().saturating_sub(MARGIN);
        let moved = place(v.track).filter(|_| !seek).and_then(|at| {
            let mut by = None;
            for (i, &rank) in known {
                let now = n.ranks[at + i];
                if (rank == NONE) != (now == NONE) {
                    return None;
                }
                if rank != NONE && (rank as usize) < safe {
                    let d = now as isize - rank as isize;
                    if *by.get_or_insert(d) != d {
                        return None;
                    }
                }
            }
            Some((at, by.unwrap_or(0)))
        });
        let shift = if let Some((at, by)) = moved {
            let to = |i: usize| i.wrapping_add_signed(by);
            v.cursor += at;
            v.next += at;
            for f in &mut v.flights {
                f.packet += at
            }
            v.shown = v.shown.map(to);
            v.pending = std::mem::take(&mut v.pending)
                .into_iter()
                .map(|(i, p)| (to(i), p))
                .collect();
            v.failed = v.failed.iter().map(|&i| to(i)).collect();
            by
        } else {
            // Begin anew at the picture for the same time.
            let from = v.shown.unwrap_or(0);
            let time = m.timeline.start(from, m.fps);
            v.started = false;
            v.shown = None;
            v.flights.clear();
            v.pending.clear();
            v.failed.clear();
            other.timeline.frame(time + 1e-6, m.fps) as isize - from as isize
        };
        for (old, new) in [
            (&mut v.ranks, &mut n.ranks),
            (&mut v.places, &mut n.places),
            (&mut v.keys, &mut n.keys),
        ] {
            std::mem::swap(old, new)
        }
        v.lost = n.lost;
        if let Some(a) = &mut self.audio {
            let at = place(a.track).filter(|_| !seek);
            match (new.audio.take(), at) {
                (Some(b), at) => {
                    a.cursor = at.map_or(usize::MAX, |at| a.cursor.saturating_add(at));
                    // The sound goes on where it is.
                    let i = a.starts.len().saturating_sub(1);
                    let by = at.map_or(0, |at| a.starts[i] - b.starts[at + i]);
                    let by = if by.abs() < m.rate as i64 / 16 { by } else { 0 };
                    a.starts = b.starts.iter().map(|s| s + by).collect();
                    a.counts = b.counts;
                    a.total = b.total.saturating_add_signed(by as isize)
                }
                (None, _) => {
                    a.starts.clear();
                    a.counts.clear();
                    a.total = 0;
                    a.cursor = usize::MAX
                }
            }
            if seek {
                m.samples.clear()
            }
        }
        self.layout = new.layout;
        self.input = new.input;
        self.captions = new.captions;
        self.tolerant = new.tolerant;
        self.missing = new.missing;
        self.notice = new.notice;
        m.recovery |= other.recovery;
        m.timeline = other.timeline;
        if !self.layout.open {
            m.fps = other.fps
        }
        Some(shift)
    }
    /// Take the packets that the reader has met by now.
    fn renew(&mut self, m: &mut Media, seek: bool) -> Option<isize> {
        let q = self.quick.as_mut()?;
        q.fresh = true;
        let mut layout = part(&mut self.input, &q.reader, q.inside, q.done)?;
        layout.origin = Some(self.origin);
        let selected = q.selected;
        // Without its file it is of no use if this fails.
        let input = std::mem::replace(&mut self.input, nothing());
        let mut other = Media::default();
        let new = Self::new(&mut other, input, layout, selected).ok()?;
        self.adopt(m, new, other, seek)
    }
    /// Whether the packets for a picture, the next one and the sound are known.
    fn enough(&self, m: &Media, frame: usize, sample: usize) -> bool {
        let (Some(q), Some(v)) = (&self.quick, &self.video) else {
            return true;
        };
        if q.done {
            return true;
        }
        let count = v.places.len();
        let heard = self.audio.as_ref().is_none_or(|a| sample + SOUND < a.total);
        let time = m.timeline.start(frame.min(count.saturating_sub(1)), m.fps);
        let time = time.max(sample as f64 / m.rate.max(1) as f64);
        // A track may have nothing for a while.
        let far = q.reader.last() - self.origin > time + 10.;
        frame + 1 < count && (frame + MARGIN < count && heard || far)
    }
    fn grow(&mut self, m: &mut Media, mut frame: usize, sample: usize) -> Option<isize> {
        let mut moved = 0;
        let begin = m.timeline.start(0, m.fps);
        loop {
            let q = self.quick.as_mut()?;
            // Longer steps in a long part, as each one looks at all of it.
            let now = q.reader.last();
            let until = now + ((now - self.origin - begin) / 8.).max(1.);
            while q.reader.last() < until && !q.done {
                q.done = !q.reader.step(&mut self.input)?
            }
            let shift = self.renew(m, false)?;
            moved += shift;
            frame = frame.saturating_add_signed(shift);
            if self.enough(m, frame, sample) {
                return Some(moved);
            }
        }
    }
    /// Read all of the file now, as nothing else helps.
    fn complete(&mut self, m: &mut Media, seek: bool) -> Result<isize, String> {
        let q = self.quick.take().ok_or("The file is complete")?;
        let whole = q.whole.and_then(|w| w.recv().ok());
        let mut whole = match whole {
            Some(w) => *w,
            None => Self::whole(&q.path, q.selected, self.origin, false)?,
        };
        let new = whole.movie.take().ok_or("Not a film")?;
        self.adopt(m, *new, whole, seek)
            .ok_or_else(|| "The file has changed".into())
    }
    fn follow(&mut self, m: &mut Media, frame: usize, sample: usize) -> Result<isize, String> {
        let Some(q) = &mut self.quick else {
            return Ok(0);
        };
        match q.whole.as_ref().map(Receiver::try_recv) {
            Some(Ok(mut whole)) => {
                if let Some(new) = whole.movie.take()
                    && let Some(shift) = self.adopt(m, *new, *whole, false)
                {
                    self.quick = None;
                    return Ok(shift);
                }
                self.quick.as_mut().unwrap().whole = None
            }
            Some(Err(TryRecvError::Disconnected)) => q.whole = None,
            _ => (),
        }
        if self.enough(m, frame, sample) {
            return Ok(0);
        }
        self.stoppable(|a| match a.grow(m, frame, sample) {
            Some(shift) => Ok(shift),
            None => a.complete(m, false),
        })
    }
    fn stoppable<T>(
        &mut self,
        run: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        let stop = self.quick.as_ref().map(|q| q.stop.clone());
        index::interruptible(stop.unwrap_or_default(), || run(self))
    }
    fn reach(&mut self, m: &mut Media, time: f64) -> Result<(), String> {
        let Some(q) = &mut self.quick else {
            return Ok(());
        };
        let sample = (time.max(0.) * m.rate as f64) as usize;
        let begin = m.timeline.start(0, m.fps);
        let end = q.reader.last() - self.origin;
        if (!q.inside || time >= begin + 0.2) && time < end + 10. {
            // What seemed the last picture may be far from that time.
            loop {
                let last = m.timeline.duration(0, m.fps);
                let frame = m.timeline.frame(time, m.fps);
                self.follow(m, frame, sample)?;
                if self.quick.as_ref().is_none_or(|q| q.done) || time < last {
                    return Ok(());
                }
            }
        }
        // The whole file may be there by now.
        if let Some(Ok(mut whole)) = q.whole.as_ref().map(Receiver::try_recv) {
            if let Some(new) = whole.movie.take()
                && self.adopt(m, *new, *whole, true).is_some()
            {
                self.quick = None;
                return Ok(());
            }
            self.quick.as_mut().unwrap().whole = None
        }
        self.stoppable(|a| match a.jump(m, time, sample) {
            Some(()) => Ok(()),
            None => a.complete(m, true).map(|_| ()),
        })
    }
    /// Read the packets around another time.
    fn jump(&mut self, m: &mut Media, time: f64, sample: usize) -> Option<()> {
        let at = time + self.origin;
        let q = self.quick.as_mut()?;
        // The sound before it brings its decoder up to date.
        let other = q.head.from(at - 0.2);
        q.inside = other.is_some();
        q.reader = other.unwrap_or_else(|| q.head.first());
        q.done = false;
        while q.reader.last() < at + 3. && !q.done {
            q.done = !q.reader.step(&mut self.input)?
        }
        self.renew(m, true)?;
        loop {
            let frame = m.timeline.frame(time, m.fps);
            if self.enough(m, frame, sample) {
                return Some(());
            }
            self.grow(m, frame, sample)?;
        }
    }
}
impl Media {
    /// Open a file for playback, by a part of it if possible. Then `reach` has
    /// to come before each jump, and `follow` before each picture.
    pub fn playback_soon(path: &Path, track: usize) -> Result<Self, String> {
        Self::soon(path, track, LEAST)
    }
    pub(crate) fn soon(path: &Path, track: usize, least: u64) -> Result<Self, String> {
        if !network::remote(path)
            && let Some(m) = Movie::quick(path, track, least)
        {
            return Ok(m);
        }
        index::active().ok_or("Open cancelled")?;
        Self::playback_track(path, track)
    }
    /// Whether only a part of the file is known.
    pub fn partly(&self) -> bool {
        self.movie.as_ref().is_some_and(|a| a.quick.is_some())
    }
    /// The captions that are known by now, if there are others than before.
    pub fn fresh_captions(&mut self) -> Option<Vec<Vec<text::Cue>>> {
        let a = self.movie.as_mut()?;
        let new = std::mem::take(&mut a.quick.as_mut()?.fresh);
        (new && !a.captions.is_empty()).then(|| a.captions.clone())
    }
    /// Read the rest of the file on another thread until `stop` is set.
    pub fn read_rest(&mut self, stop: Arc<AtomicBool>) -> Option<Receiver<Facts>> {
        let a = self.movie.as_mut()?;
        let q = a.quick.as_mut()?;
        q.stop = stop.clone();
        let (path, selected, origin) = (q.path.clone(), q.selected, a.origin);
        let (send, whole) = mpsc::channel();
        let (tell, facts) = mpsc::channel();
        let work = move || {
            let done = index::interruptible(stop, || {
                let mut m = Movie::whole(&path, selected, origin, true)?;
                let facts = Facts {
                    duration: m.duration(),
                    tracks: m.audio_tracks(),
                    captions: m.subtitle_tracks().to_vec(),
                    languages: m.languages().to_vec(),
                    chapters: m.chapters().to_vec(),
                    fonts: m.take_fonts(),
                    missing: m.missing().to_vec(),
                    notice: m.notice().map(String::from),
                    details: crate::details(&path, Some(&mut m)),
                };
                Ok((facts, m))
            });
            if let Ok((facts, m)) = done {
                let _ = send.send(Box::new(m));
                let _ = tell.send(facts);
            }
        };
        let thread = std::thread::Builder::new().name("bear-index".into());
        thread.stack_size(8 << 20).spawn(work).ok()?;
        q.whole = Some(whole);
        Some(facts)
    }
    /// Prepare for playback from a time on. The timeline may be another then.
    pub fn reach(&mut self, time: f64) -> Result<(), String> {
        let Some(mut a) = self.movie.take() else {
            return Ok(());
        };
        let done = a.reach(self, time);
        self.movie = Some(a);
        done
    }
    /// Prepare for a picture, the next one and the sound from `sample` on.
    /// Returns how many places all pictures have moved on the timeline.
    pub fn follow(&mut self, frame: usize, sample: usize) -> Result<isize, String> {
        let Some(mut a) = self.movie.take() else {
            return Ok(0);
        };
        let done = a.follow(self, frame, sample);
        self.movie = Some(a);
        done
    }
}

/// A file named by the environment has the same pictures and sound at the same
/// times, wherever playback begins and whenever the rest of it becomes known.
#[test]
#[ignore = "a Matroska film supplied by tests/quick.py"]
fn parts_equal_the_whole() {
    let path = PathBuf::from(std::env::var_os("BEAR_FILM").unwrap());
    let mut whole = Media::playback(&path).unwrap();
    let count = whole.movie.as_ref().unwrap().frame_count();
    let film = whole.timeline.clone();
    let (fps, rate, end) = (whole.fps, whole.rate as f64, whole.duration());
    let sum = |b: &[u8]| {
        b.iter()
            .fold(7u64, |a, &v| a.wrapping_mul(31).wrapping_add(v as u64))
    };
    // How much later the packet at a sample begins in the whole file.
    let offset = |m: &Media, whole: &Media, sample: i64| {
        let find = |m: &Media, pos: Option<u64>| {
            let a = m.movie.as_ref()?;
            let e = a.audio.as_ref()?;
            let packets = &a.layout.tracks[e.track].packets;
            let i = match pos {
                Some(pos) => packets.partition_point(|p| p.pos < pos),
                None => e.starts.partition_point(|&s| s <= sample).saturating_sub(1),
            };
            Some((packets.get(i)?.pos, *e.starts.get(i)?))
        };
        let known = find(m, None);
        known.map_or(0, |(pos, start)| find(whole, Some(pos)).unwrap().1 - start)
    };
    let mut seed = 11u64;
    let mut random = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 33) as usize % n
    };
    // Never, at once, and after some pictures the rest is known.
    for late in [None, Some(0), Some(9), Some(70)] {
        let mut m = Media::soon(&path, 0, 0).unwrap();
        if std::env::var_os("BEAR_LATE").is_some() {
            assert!(!m.partly() && m.audio_tracks() == 1);
            return;
        }
        assert!(m.partly(), "not opened by a part");
        assert!((m.duration() - end).abs() < 0.2);
        let facts = late.and_then(|_| m.read_rest(Arc::default()));
        let mut facts = facts.map(|rx| (rx.recv().unwrap(), m.movie.as_mut().unwrap()));
        // Hold it back until its time has come.
        let mut held = facts
            .as_mut()
            .and_then(|(_, a)| a.quick.as_mut().unwrap().whole.take());
        if let Some((f, _)) = &facts {
            assert_eq!(f.duration, end);
            assert_eq!(f.captions, whole.subtitle_tracks())
        }
        let mut times = vec![0.];
        times.extend((0..7).map(|_| film.start(random(count), fps)));
        times.push(film.start(count - 20, fps));
        for (n, time) in times.into_iter().enumerate() {
            m.reach(time).unwrap();
            let mut frame = m.timeline.frame(time, fps);
            let mut real = film.frame(time, fps);
            let mut sample = (time * rate) as usize;
            for i in 0..if n == 0 { 400 } else { 90 } {
                if late.is_some_and(|l| i == l && n == 3) {
                    m.movie.as_mut().unwrap().quick.as_mut().unwrap().whole = held.take()
                }
                let moved = m.follow(frame, sample).unwrap();
                frame = frame.checked_add_signed(moved).unwrap();
                let place = (film.start(real, fps), m.timeline.start(frame, fps));
                assert!(
                    (place.0 - place.1).abs() < 1e-4,
                    "{late:?} {n} {i} {place:?}"
                );
                m.prepare(frame).unwrap();
                whole.prepare(real).unwrap();
                assert!(
                    sum(&m.frames[0]) == sum(&whole.frames[0]),
                    "picture {real} for {late:?} in run {n} after {i}"
                );
                let next = ((film.start(real + 1, fps).min(end)) * rate) as usize;
                let mut wrong = 0f32;
                let off = offset(&m, &whole, sample as i64);
                assert!(off.abs() <= rate as i64 / 900, "sound is {off} off");
                while whole.movie.as_ref().unwrap().audio.is_some() && sample < next {
                    // The times in the file are rounded.
                    let near = (sample as i64 + off).max(0) as usize;
                    let (a, b) = (m.sample(sample).unwrap(), whole.sample(near).unwrap());
                    wrong = wrong.max((a[0] - b[0]).abs());
                    sample += 1
                }
                sample = sample.max(next);
                assert!(
                    wrong < 0.01,
                    "sound at {real} for {late:?} in run {n}: {wrong}"
                );
                (frame, real) = (frame + 1, real + 1);
                if real == count {
                    break;
                }
            }
        }
        assert_eq!(m.partly(), late.is_none());
    }
}
