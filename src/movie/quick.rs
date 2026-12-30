// Start of a film without reading all of the file first. Only the packets
// around the place that plays are known at the beginning. They follow each
// other in the same order as in the whole file, so the complete list can take
// their place later without anybody noticing.
use super::*;
use crate::{
    asf,
    demux::start::{Start, Walk, begin},
};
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
    start: Start,
    reader: Box<dyn Walk>,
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
    /// The same, which waits for a jump because its times are others.
    ready: Option<Box<Media>>,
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
/// Whether the reader has yet to come to a time.
fn before(reader: &dyn Walk, time: f64) -> bool {
    let last = reader.last();
    last.is_nan() || last < time
}
/// The packets that the reader has met, ready for playback.
fn part(input: &mut Input, reader: &dyn Walk, inside: bool, done: bool) -> Option<Layout> {
    let mut layout = reader.layout(input)?;
    layout.open = !done;
    for t in &mut layout.tracks {
        if !done && t.joined.is_some() {
            // Its end may be missing.
            t.packets.pop();
        }
        if inside && t.codec.video() {
            // Nothing can be made of what comes before a key picture.
            let n = t.packets.iter().take_while(|p| !p.key).count();
            t.packets.drain(..n);
            for c in &mut t.changes {
                c.0 = c.0.saturating_sub(n)
            }
        }
        if t.packets.is_empty() {
            continue;
        }
        demux::frames::unshown(input, t)?;
        demux::frames::lead(input, t)?;
        demux::frames::reorder(input, t)?
    }
    Some(layout)
}
fn nothing() -> Input {
    Input::new(Box::new(std::io::Cursor::new(vec![]))).unwrap()
}
impl Ear {
    fn adopt(&mut self, new: Option<Ear>, at: Option<usize>, rate: u32) {
        match new {
            Some(b) => {
                self.track = b.track;
                self.cursor = at.map_or(usize::MAX, |at| self.cursor.saturating_add(at));
                // The sound goes on where it is.
                let i = self.starts.len().saturating_sub(1);
                let by = at.map_or(0, |at| self.starts[i] - b.starts[at + i]);
                let by = if by.abs() < rate as i64 / 16 { by } else { 0 };
                self.starts = b.starts.iter().map(|s| s + by).collect();
                self.counts = b.counts;
                self.total = b.total.saturating_add_signed(by as isize)
            }
            None => {
                self.starts.clear();
                self.counts.clear();
                self.total = 0;
                self.cursor = usize::MAX
            }
        }
    }
}

impl View {
    /// Shift buffered pictures and work in flight onto the complete index.
    fn rebase(&mut self, film: &Track, at: usize, by: isize) {
        let applied = |packet: usize| film.changes.partition_point(|c| c.0 < packet);
        let to = |i: usize| i.wrapping_add_signed(by);
        self.cursor += at;
        self.next += at;
        for f in &mut self.flights {
            f.packet += at;
            f.applied = applied(f.packet)
        }
        self.applied = applied(self.next);
        self.shown = self.shown.map(to);
        self.pending = std::mem::take(&mut self.pending)
            .into_iter()
            .map(|(i, p)| (to(i), p))
            .collect();
        self.failed = self.failed.iter().map(|&i| to(i)).collect();
    }
}

impl Movie {
    /// Open a file by its first seconds. None if that is not possible.
    fn quick(path: &Path, selected: usize, least: u64) -> Option<Media> {
        // A download may have gaps.
        if whole_name(&path.file_name()?.to_string_lossy()).1 {
            return None;
        }
        let mut input = Input::new(Box::new(File::open(path).ok()?))?;
        if input.len < least || Holes::scan(&mut input, false)?.any() {
            return None;
        }
        let (mut reader, head) = begin(&mut input)?;
        input.read_ahead();
        let mut first = None;
        while first.is_none_or(|t| before(&*reader, t + 3.)) {
            if reader.place() > 64 << 20 && first.is_none() || !reader.step(&mut input)? {
                return None;
            }
            first = first.or(Some(reader.last()).filter(|t| !t.is_nan()))
        }
        if reader.damaged() {
            return None;
        }
        let layout = part(&mut input, &*reader, false, false)?;
        // Sound that begins later would be taken for missing.
        let mut played = layout.tracks.iter().filter(|t| !t.codec.text());
        if played.any(|t| t.packets.is_empty() && (t.codec.video() || t.codec.audio())) {
            return None;
        }
        let start = Start::new(&mut input, &*reader, head, &layout, first?)?;
        let mut m = Media::default();
        let mut a = Self::new(&mut m, input, layout, selected).ok()?;
        a.video.as_ref()?;
        a.quick = Some(Quick {
            duration: start.end() - a.origin,
            start,
            reader,
            inside: false,
            done: false,
            fresh: false,
            path: path.into(),
            selected,
            whole: None,
            ready: None,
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
    fn adopt(&mut self, m: &mut Media, other: &mut Media, seek: bool) -> Option<isize> {
        let new = other.movie.as_mut()?;
        let (Some(v), Some(n)) = (&mut self.video, &new.video) else {
            return None;
        };
        let id = |a: &Self, track: usize| a.layout.tracks[track].id;
        let sound = |a: &Self| a.audio.as_ref().map(|e| id(a, e.track));
        let (heard, hears) = (self.audio.as_ref().map(|a| a.track), sound(new));
        let known = heard.map(|i| self.layout.tracks[i].id);
        if self.layout.tracks[v.track].id != id(new, n.track) || hears.is_some() && hears != known {
            return None;
        }
        // Where the known packets are among the new ones.
        let place = |old: usize, new: &Track| {
            let old = &self.layout.tracks[old];
            let first = old.place(old.packets.first()?);
            let at = new.packets.partition_point(|p| new.place(p) < first);
            let same = new.packets.len() >= at + old.packets.len()
                && (old.packets.iter().zip(&new.packets[at..]))
                    .all(|(a, b)| old.place(a) == new.place(b));
            same.then_some(at)
        };
        let film = &new.layout.tracks[n.track];
        let known = v.ranks.iter().enumerate();
        let safe = v.places.len().saturating_sub(MARGIN);
        let moved = place(v.track, film).filter(|_| !seek).and_then(|at| {
            let mut by = None;
            for (i, &rank) in known {
                let now = n.ranks[at + i];
                // Pictures in front of a key picture can be shown if the ones
                // before it are known.
                if rank != NONE && now == NONE {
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
        if let (Some((_, by)), Some(i)) = (moved, v.shown) {
            let now = other.timeline.start(i.saturating_add_signed(by), m.fps);
            if (now - m.timeline.start(i, m.fps)).abs() > 0.1 {
                // The clock starts again somewhere before this picture.
                return None;
            }
        }
        let places = heard.and_then(|a| {
            let new = &new.layout.tracks[new.audio.as_ref()?.track];
            place(a, new).filter(|_| !seek)
        });

        let mut n = new.video.take()?;
        let shift = if let Some((at, by)) = moved {
            v.rebase(film, at, by);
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
        v.track = n.track;
        if let Some(a) = &mut self.audio {
            a.adopt(new.audio.take(), places, m.rate);
            if seek {
                m.samples.clear()
            }
        }
        self.layout = std::mem::take(&mut new.layout);
        self.input = std::mem::replace(&mut new.input, nothing());
        self.captions = std::mem::take(&mut new.captions);
        self.tolerant = new.tolerant;
        self.missing = std::mem::take(&mut new.missing);
        self.notice = new.notice.take();
        m.recovery |= other.recovery;
        m.timeline = std::mem::take(&mut other.timeline);
        if !self.layout.open {
            m.fps = other.fps
        }
        Some(shift)
    }
    /// Take the packets that the reader has met by now.
    fn renew(&mut self, m: &mut Media, seek: bool) -> Option<isize> {
        let q = self.quick.as_mut()?;
        q.fresh = true;
        let mut layout = part(&mut self.input, &*q.reader, q.inside, q.done)?;
        layout.origin = Some(self.origin);
        let id = self.layout.tracks[self.video.as_ref()?.track].id;
        let mut film = layout.tracks.iter().filter(|t| t.id == id);
        if film.all(|t| !t.codec.video() || t.packets.is_empty()) {
            return None;
        }
        let selected = q.selected;
        // Without its file it is of no use if this fails.
        let input = std::mem::replace(&mut self.input, nothing());
        let mut other = Media::default();
        let new = Self::new(&mut other, input, layout, selected).ok()?;
        other.movie = Some(Box::new(new));
        let done = self.adopt(m, &mut other, seek);
        if let (None, Some(new)) = (done, other.movie) {
            self.input = new.input
        }
        done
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
            let now = q.reader.last().max(self.origin);
            let until = now + ((now - self.origin - begin) / 8.).max(1.);
            while before(&*q.reader, until) && !q.done {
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
        let whole = q.ready.or_else(|| q.whole?.recv().ok());
        let mut whole = match whole {
            Some(w) => *w,
            None => Self::whole(&q.path, q.selected, self.origin, false)?,
        };
        self.adopt(m, &mut whole, seek)
            .or_else(|| self.adopt(m, &mut whole, true))
            .ok_or_else(|| "The file has changed".into())
    }
    fn follow(&mut self, m: &mut Media, frame: usize, sample: usize) -> Result<isize, String> {
        let Some(q) = &mut self.quick else {
            return Ok(0);
        };
        match q.whole.as_ref().map(Receiver::try_recv) {
            Some(Ok(mut whole)) => {
                if let Some(shift) = self.adopt(m, &mut whole, false) {
                    self.quick = None;
                    return Ok(shift);
                }
                let q = self.quick.as_mut().unwrap();
                (q.whole, q.ready) = (None, Some(whole))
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
        // The whole file may be there by now.
        if let Some(mut whole) = q.ready.take().or_else(|| q.whole.as_ref()?.try_recv().ok()) {
            if self.adopt(m, &mut whole, true).is_some() {
                self.quick = None;
                return Ok(());
            }
            self.quick.as_mut().unwrap().whole = None
        }
        let Some(q) = &mut self.quick else {
            return Ok(());
        };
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
        self.stoppable(|a| match a.jump(m, time, sample) {
            Some(()) => Ok(()),
            None => a.complete(m, true).map(|_| ()),
        })
    }
    /// Read the packets around another time.
    fn jump(&mut self, m: &mut Media, time: f64, sample: usize) -> Option<()> {
        // The sound before it brings its decoder up to date. A place found by
        // time stamps may be behind the key picture that is needed.
        for back in [0.2, 2., 6., 20., 60.] {
            let at = time + self.origin;
            let q = self.quick.as_mut()?;
            (q.reader, q.inside) = q.start.from(&mut self.input, at - back)?;
            q.done = false;
            while before(&*q.reader, at + 3.) && !q.done {
                q.done = !q.reader.step(&mut self.input)?
            }
            let inside = q.inside;
            let found = self.renew(m, true);
            let heard = self.audio.as_ref().and_then(|a| a.starts.first());
            let late =
                m.timeline.start(0, m.fps) > time || heard.is_some_and(|&s| s > sample as i64);
            if found.is_some() && !(inside && late) {
                loop {
                    let frame = m.timeline.frame(time, m.fps);
                    if self.enough(m, frame, sample) {
                        return Some(());
                    }
                    self.grow(m, frame, sample)?;
                }
            }
            if !inside {
                break;
            }
        }
        None
    }
}
/// Open all of a file on another thread until `stop` is set.
pub(crate) fn rest(
    path: PathBuf,
    stop: Arc<AtomicBool>,
    open: impl FnOnce() -> Result<Media, String> + Send + 'static,
) -> Option<(Receiver<Box<Media>>, Receiver<Facts>)> {
    let (send, whole) = mpsc::channel();
    let (tell, facts) = mpsc::channel();
    let work = move || {
        let done = index::interruptible(stop, || {
            let mut m = open()?;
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
    Some((whole, facts))
}
impl Media {
    /// Open a file for playback, by a part of it if possible. Then `reach` has
    /// to come before each jump, and `follow` before each picture.
    pub fn playback_soon(path: &Path, track: usize) -> Result<Self, String> {
        Self::soon(path, track, LEAST)
    }
    /// The same for files of at least so many bytes. Tests have small ones.
    #[doc(hidden)]
    pub fn soon(path: &Path, track: usize, least: u64) -> Result<Self, String> {
        if !network::remote(path)
            && let Some(m) = Movie::quick(path, track, least)
        {
            return Ok(m);
        }
        if track == 0
            && !network::remote(path)
            && let Some(m) = asf::quick(path, least)
        {
            return Ok(m);
        }
        index::active().ok_or("Open cancelled")?;
        Self::playback_track(path, track)
    }
    /// Whether only a part of the file is known.
    pub fn partly(&self) -> bool {
        self.movie.as_ref().is_some_and(|a| a.quick.is_some())
            || self
                .stream
                .as_ref()
                .is_some_and(|s| s.wmv().is_some_and(asf::partly))
    }
    /// The captions that are known by now, if there are others than before.
    pub fn fresh_captions(&mut self) -> Option<Vec<Vec<text::Cue>>> {
        let a = self.movie.as_mut()?;
        let new = std::mem::take(&mut a.quick.as_mut()?.fresh);
        (new && !a.captions.is_empty()).then(|| a.captions.clone())
    }
    /// Read the rest of the file on another thread until `stop` is set.
    pub fn read_rest(&mut self, stop: Arc<AtomicBool>) -> Option<Receiver<Facts>> {
        if let Some(s) = &mut self.stream {
            return asf::read_rest(s.wmv_mut()?, stop);
        }
        let a = self.movie.as_mut()?;
        let q = a.quick.as_mut()?;
        q.stop = stop.clone();
        let (path, selected, origin) = (q.path.clone(), q.selected, a.origin);
        let (whole, facts) = rest(q.path.clone(), stop, move || {
            Movie::whole(&path, selected, origin, true)
        })?;
        q.whole = Some(whole);
        Some(facts)
    }
    /// Prepare for playback from a time on. The timeline may be another then.
    pub fn reach(&mut self, time: f64) -> Result<(), String> {
        if let Some(mut s) = self.stream.take() {
            let done = s.wmv_mut().map_or(Ok(()), |v| asf::reach(v, self, time));
            self.stream = Some(s);
            return done;
        }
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
        if let Some(mut s) = self.stream.take() {
            let video = s.wmv_mut();
            let done = video.map_or(Ok(0), |v| asf::follow(v, self, frame, sample));
            self.stream = Some(s);
            return done;
        }
        let Some(mut a) = self.movie.take() else {
            return Ok(0);
        };
        let done = a.follow(self, frame, sample);
        self.movie = Some(a);
        done
    }
}

#[cfg(test)]
impl Media {
    fn late(&mut self) -> &mut Option<Receiver<Box<Media>>> {
        match (&mut self.movie, &mut self.stream) {
            (Some(a), _) => &mut a.quick.as_mut().unwrap().whole,
            (_, Some(s)) => asf::late(s.wmv_mut().unwrap()),
            _ => unreachable!(),
        }
    }
}
#[cfg(test)]
fn picture_sum(b: &[u8]) -> u64 {
    b.iter()
        .fold(7u64, |a, &v| a.wrapping_mul(31).wrapping_add(v as u64))
}
#[cfg(test)]
fn sample_offset(m: &Media, whole: &Media, sample: i64) -> i64 {
    if let (Some(a), Some(b)) = (&whole.stream, &m.stream) {
        return -asf::offset(a.wmv().unwrap(), b.wmv().unwrap());
    }
    let find = |m: &Media, place: Option<(u64, u64)>| {
        let a = m.movie.as_ref()?;
        let e = a.audio.as_ref()?;
        let t = &a.layout.tracks[e.track];
        let i = match place {
            Some(place) => t.packets.partition_point(|p| t.place(p) < place),
            None => e.starts.partition_point(|&s| s <= sample).saturating_sub(1),
        };
        Some((t.place(t.packets.get(i)?), *e.starts.get(i)?))
    };
    let known = find(m, None);
    known.map_or(0, |(place, start)| {
        find(whole, Some(place)).unwrap().1 - start
    })
}

#[cfg(test)]
fn count_frames(whole: &Media) -> (usize, bool) {
    match (&whole.movie, &whole.stream) {
        (Some(a), _) => (a.frame_count(), a.audio.is_some()),
        (_, s) => {
            let v = s.as_ref().unwrap().wmv().unwrap();
            (v.count(), asf::audible(v))
        }
    }
}
/// A file named by the environment has the same pictures and sound at the same
/// times, wherever playback begins and whenever the rest of it becomes known.
#[test]
#[ignore = "a film supplied by tests/quick.py"]
fn parts_equal_the_whole() {
    let path = PathBuf::from(std::env::var_os("BEAR_FILM").unwrap());
    let mut whole = Media::playback(&path).unwrap();
    whole.enable_recovery();

    let (count, heard) = count_frames(&whole);
    let film = whole.timeline.clone();
    let (fps, rate, end) = (whole.fps, whole.rate as f64, whole.duration());
    let mut seed = 11u64;
    let mut random = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 33) as usize % n
    };
    // Bytes tell the time in an AVI file, and some of them are no sound.
    let slack = if path.extension().is_some_and(|e| e == "avi") {
        30
    } else {
        900
    };
    // Some films need the rest for a jump.
    let waits = std::env::var_os("BEAR_WAITS").is_some();
    // Never, at once, and after some pictures the rest is known.
    for late in [None, Some(0), Some(9), Some(70)] {
        let mut m = Media::soon(&path, 0, 0).unwrap();
        m.enable_recovery();
        if std::env::var_os("BEAR_LATE").is_some() {
            assert!(!m.partly() && m.audio_tracks() == 1);
            return;
        }
        assert!(m.partly(), "not opened by a part");
        assert!(
            // It is an estimate if the time stamps are no guide.
            (m.duration() - end).abs() < if waits { end / 2. } else { 0.2 },
            "{} instead of {end}",
            m.duration()
        );
        let facts = late.and_then(|_| m.read_rest(Arc::default()));
        let facts = facts.map(|rx| rx.recv().unwrap());
        // Hold it back until its time has come.
        let mut held = m.late().take();
        if let Some(f) = &facts {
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
                if late.is_some_and(|l| i == l && n == 3) && m.partly() {
                    *m.late() = held.take()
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
                    picture_sum(&m.frames[0]) == picture_sum(&whole.frames[0]),
                    "picture {real} for {late:?} in run {n} after {i}"
                );
                let next = ((film.start(real + 1, fps).min(end)) * rate) as usize;
                let mut wrong = 0f32;
                let off = sample_offset(&m, &whole, sample as i64);
                assert!(off.abs() <= rate as i64 / slack, "sound is {off} off");
                while heard && sample < next {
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
        assert!(waits || m.partly() == late.is_none());
    }
}
