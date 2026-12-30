// Start of an ASF film without reading all of the file first, like the start
// of other films in movie/quick.rs. Presentation times are the same in every
// part of a file, so they tell which pictures of two parts are the same.
use super::*;
use crate::{
    demux::{Holes, start::search},
    movie::{
        quick::{Facts, rest},
        whole_name,
    },
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::AtomicBool,
        mpsc::{Receiver, TryRecvError},
    },
};
/// So many pictures at the end of a part may still change places with others.
const MARGIN: usize = 32;
/// Samples that are decoded at a time, and those of some packets more.
const SOUND: usize = 65536;
/// The rest of the file, read on another thread.
type Whole = Receiver<Box<Media>>;
pub(crate) struct Quick {
    film: Film,
    input: Input,
    path: PathBuf,
    /// Presentation time of the beginning in milliseconds.
    origin: usize,
    /// Length in seconds.
    end: f64,
    /// Places in the file and their times, if jumps are possible.
    marks: Option<Vec<(u64, f64)>>,
    /// The part does not begin where the file does.
    inside: bool,
    /// The part reaches the end of the file.
    done: bool,
    whole: Option<Whole>,
    stop: Arc<AtomicBool>,
}
impl Quick {
    pub fn duration(&self, known: f64) -> f64 {
        if self.done {
            known
        } else {
            known.max(self.end)
        }
    }
    /// Read on until a time in seconds.
    fn read(&mut self, time: f64) -> Option<()> {
        while !self.done && self.film.last().is_none_or(|t| self.time(t) < time) {
            self.done = !self.film.advance(&mut self.input)?
        }
        Some(())
    }
    fn time(&self, stamp: usize) -> f64 {
        (stamp as f64 - self.origin as f64) / 1000.
    }
    /// What has been read, ready for playback.
    fn part(&self) -> Option<Video> {
        let cut = |p: &Option<Parser>| p.as_ref().map(|p| p.part(self.inside));
        let sound = match cut(&self.film.audio) {
            Some(p) => Some(Reader::new(&self.path, p?, !self.done)?),
            None => None,
        };
        let film = cut(&self.film.video)??;
        Video::new(&self.path, film, sound, Some(self.origin), self.inside)
    }
    fn stamp(film: &Film, input: &mut Input, pos: u64) -> Option<f64> {
        let mut film = film.enter(pos);
        while film.last().is_none() {
            if !film.advance(input)? {
                return None;
            }
        }
        film.last().map(|t| t as f64)
    }
}
impl Film {
    fn advance(&mut self, input: &mut Input) -> Option<bool> {
        let tracks = |f: &Self| (f.video.is_some(), f.audio.is_some());
        let before = tracks(self);
        let more = self.step(&mut |pos, n| Some(input.get(pos, n)?.to_vec()))?;
        // A damaged track is a matter for the whole file.
        (tracks(self) == before).then_some(more)
    }
    /// The latest time that has been read.
    fn last(&self) -> Option<usize> {
        let parts = [&self.video, &self.audio].into_iter().flatten();
        parts
            .filter(|p| p.first_ms.is_some())
            .map(|p| p.last_ms)
            .max()
    }
    fn place(&self) -> u64 {
        self.base + self.next * self.size as u64
    }
    /// Read from the packet at a place on.
    fn enter(&self, pos: u64) -> Self {
        let new = |p: &Option<Parser>, video| {
            let p = p.as_ref()?;
            let mut new = Parser::new(p.id, p.fmt.clone(), video);
            new.waiting = true;
            Some(new)
        };
        Self {
            video: new(&self.video, true),
            audio: new(&self.audio, false),
            next: pos.saturating_sub(self.base) / self.size as u64,
            ..*self
        }
    }
}
impl Parser {
    /// A copy with complete objects only.
    fn part(&self, inside: bool) -> Option<Self> {
        let mut p = self.clone();
        let (entries, bytes, pictures) = self.complete;
        p.track.entries.truncate(entries);
        p.track.length = bytes;
        p.remaining = 0;
        if let Some(v) = &mut p.pictures {
            v.truncate(pictures);
            // Pictures in front of the first one need others before it.
            let lead = v.iter().skip(1).take_while(|p| p.4).count();
            if inside && lead > 0 {
                v[0].1 = v[lead].1;
                v.drain(1..=lead);
            }
        }
        (bytes > 0).then_some(p)
    }
}
/// Open a file by its first seconds. None if that is not possible.
pub(crate) fn quick(path: &Path, least: u64) -> Option<Media> {
    if whole_name(&path.file_name()?.to_string_lossy()).1 {
        return None;
    }
    let mut input = Input::new(Box::new(File::open(path).ok()?))?;
    if input.peek(0, 16) != HEADER || input.len < least || Holes::scan(&mut input, false)?.any() {
        return None;
    }
    let film = Film::open(&mut |pos, n| Some(input.get(pos, n)?.to_vec()))?;
    film.video.as_ref()?;
    let tag = match &film.audio {
        Some(p) => short(&p.fmt, 0)?,
        None => 1,
    };
    if tag == 10 {
        return None;
    }
    input.read_ahead();
    let mut q = Quick {
        film,
        input,
        path: path.into(),
        origin: 0,
        end: 0.,
        marks: None,
        inside: false,
        done: false,
        whole: None,
        stop: Arc::default(),
    };
    let mut first = None;
    while first.is_none_or(|t| q.film.last() < Some(t + 3000)) {
        if !q.film.advance(&mut q.input)? {
            return None;
        }
        first = first.or(q.film.last())
    }
    // Sound that begins later would be taken for missing.
    let parts = [&q.film.video, &q.film.audio];
    if parts.into_iter().flatten().any(|p| p.complete.1 == 0) {
        return None;
    }
    // The origin is that of the whole file, as both tracks have begun.
    let heard = match cut_start(&q.film.audio) {
        Some(t) => Some(t?),
        None => None,
    };
    let seen = q.film.video.as_ref()?.first_ms?;
    q.origin = heard.map_or(seen, |t| t.min(seen));
    // These begin at any place without the sound before it.
    let free = matches!(tag, 1 | 3 | 6 | 7 | 0x50 | 0x55 | 0x161 | 0x2000);
    q.survey(first?, free)?;
    let mut video = q.part()?;
    video.quick = Some(Box::new(q));
    Media::wmv(path, video)
}
fn cut_start(p: &Option<Parser>) -> Option<Option<usize>> {
    p.as_ref().map(Parser::audio_start)
}
impl Quick {
    /// Find the length and whether the times rise all through the file.
    fn survey(&mut self, first: usize, free: bool) -> Option<()> {
        let film = &self.film;
        let (place, last) = (film.place(), film.last()?);
        let stop = film.base + film.count * film.size as u64;
        let pace = (last - first) as f64 / (place - film.base) as f64;
        self.end = self.time(first) + (stop - film.base) as f64 * pace / 1000.;
        let size = ((3000. / pace) as u64).clamp(1 << 20, 32 << 20);
        let tail = stop.saturating_sub(size).max(place);
        let mut end = film.enter(tail);
        while end.advance(&mut self.input)? {}
        let last_ms = end.last()?;
        if last_ms < last {
            return Some(());
        }
        // The last picture stays for a while.
        let step = end.video.as_ref().and_then(|p| {
            let v = p.pictures.as_ref()?;
            let n = v.len().checked_sub(1).filter(|&n| n > 0)?;
            Some((v[n].1.checked_sub(v[0].1)?) as f64 / n as f64)
        });
        let seen = end.video.as_ref().map_or(0, |p| p.last_ms) as f64 + step.unwrap_or(40.);
        let end = seen.max(last_ms as f64);
        let mut marks = vec![(film.base, first as f64), (place, last as f64)];
        self.input.stride(1 << 16);
        let mut rising = true;
        for i in 1..6 {
            let pos = place + (tail - place) / 6 * i;
            let time = Self::stamp(film, &mut self.input, pos)?;
            rising &= time >= marks.last()?.1 && time <= end;
            marks.push((pos, time))
        }
        self.input.read_ahead();
        if rising {
            self.end = (end - self.origin as f64) / 1000.;
            self.marks = free.then_some(marks)
        }
        Some(())
    }
    /// Read from a place shortly before a time on.
    fn enter(&mut self, time: f64) -> Option<()> {
        let at = time * 1000. + self.origin as f64;
        let stop = self.film.base + self.film.count * self.film.size as u64;
        let limit = (stop, self.end * 1000. + self.origin as f64);
        self.input.stride(1 << 16);
        let (film, input) = (&self.film, &mut self.input);
        let place = search(self.marks.as_mut()?, limit, at, 1000., &mut |pos| {
            Self::stamp(film, input, pos)
        });
        self.input.read_ahead();
        let place = place?;
        self.film = self.film.enter(place);
        self.inside = place > self.film.base;
        self.done = false;
        Some(())
    }
}
impl Pictures {
    /// How many places the pictures of a part are further on in this file.
    fn shift(&self, part: &Self) -> Option<usize> {
        let safe = part.times.len().saturating_sub(MARGIN).max(1);
        let by = (self.times.binary_search(&part.times[0]).ok())?;
        let same = |i: usize| {
            let coded = |p: &Self, i: usize| p.display.get(i).map(|&k| p.offsets[k]);
            let (Some(a), Some(b)) = (coded(part, i), coded(self, i + by)) else {
                return false;
            };
            Some(&part.times[i]) == self.times.get(i + by) && a.end - a.start == b.end - b.start
        };
        (0..safe).all(same).then_some(by)
    }
}
impl Video {
    /// Go on with another part. Returns how many places the pictures have
    /// moved, or nothing if they do not fit.
    fn adopt(&mut self, m: &mut Media, mut new: Self, seek: bool) -> Option<isize> {
        let open = new.quick.is_some() || self.quick.is_some();
        let moved = new.pictures.shift(&self.pictures).filter(|_| !seek);
        if moved.is_none() && !seek {
            return None;
        }
        if let (Some((a, _)), Some((b, count))) = (&self.audio, &mut new.audio)
            && !seek
        {
            b.resume(a);
            // The sound goes on where it is.
            let by = b.offset(a).filter(|by| by.abs() < b.rate as i64 / 16);
            if let Some(by) = by
                && let Some(delay) = b.delay.checked_add_signed(by as isize)
            {
                b.delay = delay;
                *count = count.saturating_add_signed(by)
            }
        }
        if open {
            new.pictures.fps = self.pictures.fps
        }
        let shift = if let Some(by) = moved {
            // The first picture is coded in front of those shown before it.
            let to = |i: usize| match self.pictures.display.first() {
                Some(&k) if k == i => new.pictures.display[by],
                _ => i + by,
            };
            self.current = self.current.map(to);
            self.decoded_from = to(self.decoded_from);
            by as isize
        } else {
            self.current = None;
            m.samples.clear();
            0
        };
        self.pictures = new.pictures;
        self.input = new.input;
        self.audio = new.audio;
        m.timeline = self.pictures.timeline.clone();
        Some(shift)
    }
    fn renew(&mut self, m: &mut Media, seek: bool) -> Option<isize> {
        let new = self.quick.as_ref()?.part()?;
        self.adopt(m, new, seek)
    }
    /// Whether the data for a picture, the next one and the sound are known.
    fn enough(&self, m: &Media, frame: usize, sample: usize) -> bool {
        let Some(q) = self.quick.as_ref().filter(|q| !q.done) else {
            return true;
        };
        let count = self.count();
        let heard = (self.audio.as_ref()).is_none_or(|a| ((sample + SOUND) as u64) < a.1);
        let time = m.timeline.start(frame.min(count - 1), m.fps);
        let time = time.max(sample as f64 / m.rate.max(1) as f64);
        let far = q.film.last().is_some_and(|t| q.time(t) > time + 10.);
        frame + 1 < count && (frame + MARGIN < count && heard || far)
    }
    fn grow(&mut self, m: &mut Media, mut frame: usize, sample: usize) -> Option<isize> {
        let mut moved = 0;
        let begin = m.timeline.start(0, m.fps);
        loop {
            let q = self.quick.as_mut()?;
            // Longer steps in a long part, as each one looks at all of it.
            let now = q.film.last().map_or(0., |t| q.time(t));
            q.read(now + ((now - begin) / 8.).max(1.))?;
            let shift = self.renew(m, false)?;
            moved += shift;
            frame = frame.saturating_add_signed(shift);
            if self.enough(m, frame, sample) {
                return Some(moved);
            }
        }
    }
    /// All of the file, as nothing else helps.
    fn complete(&mut self, m: &mut Media, seek: bool) -> Result<isize, String> {
        let q = self.quick.take().ok_or("The file is complete")?;
        let whole = match q.whole.and_then(|w| w.recv().ok()) {
            Some(w) => w,
            None => Box::new(Media::wmv_whole(&q.path).ok_or("Invalid stream")?),
        };
        self.take(m, whole, seek)
            .ok_or_else(|| "The file has changed".into())
    }
    fn take(&mut self, m: &mut Media, whole: Box<Media>, seek: bool) -> Option<isize> {
        let whole = *whole.into_wmv()?;
        self.quick = None;
        if seek || whole.pictures.shift(&self.pictures).is_some() {
            return self.adopt(m, whole, seek);
        }
        // Begin anew at the picture for the same time.
        let shown = self.current.unwrap_or(0);
        let place = |i: &usize| *i == shown;
        let from = self.pictures.display.iter().position(place).unwrap_or(0);
        let time = m.timeline.start(from, m.fps);
        self.adopt(m, whole, true)?;
        Some(m.timeline.frame(time + 1e-6, m.fps) as isize - from as isize)
    }
    fn follow(&mut self, m: &mut Media, frame: usize, sample: usize) -> Result<isize, String> {
        let Some(q) = &mut self.quick else {
            return Ok(0);
        };
        match q.whole.as_ref().map(Receiver::try_recv) {
            Some(Ok(whole)) => {
                return self
                    .take(m, whole, false)
                    .ok_or_else(|| "The file has changed".into());
            }
            Some(Err(TryRecvError::Disconnected)) => q.whole = None,
            _ => (),
        }
        if self.enough(m, frame, sample) {
            return Ok(0);
        }
        self.stoppable(|v| match v.grow(m, frame, sample) {
            Some(shift) => Ok(shift),
            None => v.complete(m, false),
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
        let sample = (time.max(0.) * m.rate as f64) as usize;
        let Some(q) = &mut self.quick else {
            return Ok(());
        };
        if let Some(whole) = q.whole.as_ref().and_then(|w| w.try_recv().ok()) {
            let done = self.take(m, whole, true);
            return done
                .map(|_| ())
                .ok_or_else(|| "The file has changed".into());
        }
        let begin = m.timeline.start(0, m.fps);
        let end = q.film.last().map_or(0., |t| q.time(t));
        if (!q.inside || time >= begin + 0.2) && time < end + 10. {
            loop {
                let last = m.timeline.duration(0, m.fps);
                let frame = m.timeline.frame(time, m.fps);
                self.follow(m, frame, sample)?;
                if self.quick.as_ref().is_none_or(|q| q.done) || time < last {
                    return Ok(());
                }
            }
        }
        self.stoppable(|v| match v.jump(m, time, sample) {
            Some(()) => Ok(()),
            None => v.complete(m, true).map(|_| ()),
        })
    }
    /// Read the packets around another time.
    fn jump(&mut self, m: &mut Media, time: f64, sample: usize) -> Option<()> {
        // The sound before it brings its decoder up to date. The key picture
        // that is needed may be further back.
        for back in [0.5, 2., 6., 20., 60.] {
            let q = self.quick.as_mut()?;
            q.enter(time - back)?;
            q.read(time + 3.)?;
            let inside = q.inside;
            let found = self.renew(m, true);
            let late = m.timeline.start(0, m.fps) > time
                || (self.audio.as_ref())
                    .is_some_and(|(a, _)| a.delay + a.rate as usize / 8 > sample);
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
impl Reader {
    /// The byte of this sound at which a part of it begins, and the sample.
    fn place(&self, part: &Self) -> Option<(u64, usize)> {
        let place = part.input.get_ref().place(0)?;
        let byte = self.input.get_ref().find(place)?;
        let sample = match &self.audio {
            Audio::Wma(a) => a.at(byte)?,
            Audio::Pcm(_, stride) => byte as usize / *stride,
            _ if byte == 0 => 0,
            _ => return None,
        };
        Some((byte, sample))
    }
    /// How much later a part of this sound begins than here.
    fn offset(&self, part: &Self) -> Option<i64> {
        let (_, sample) = self.place(part)?;
        Some(part.delay as i64 - (self.delay + sample) as i64)
    }
    /// Take over what the decoder for a part knows.
    fn resume(&mut self, part: &Self) {
        let place = self.place(part);
        if let (Some((byte, _)), Audio::Wma(a), Audio::Wma(b)) =
            (place, &mut self.audio, &part.audio)
        {
            a.resume(b, byte)
        }
    }
}
#[cfg(test)]
pub(crate) fn late(v: &mut Video) -> &mut Option<Whole> {
    &mut v.quick.as_mut().unwrap().whole
}
#[cfg(test)]
pub(crate) fn audible(v: &Video) -> bool {
    v.audio.is_some()
}
#[cfg(test)]
pub(crate) fn offset(whole: &Video, part: &Video) -> i64 {
    let sound = |v: &Video| v.audio.is_some();
    assert_eq!(sound(whole), sound(part));
    match (&whole.audio, &part.audio) {
        (Some((a, _)), Some((b, _))) => a.offset(b).unwrap_or(0),
        _ => 0,
    }
}
/// Whether only a part of the file is known.
pub(crate) fn partly(v: &Video) -> bool {
    v.quick.is_some()
}
pub(crate) fn follow(
    v: &mut Video,
    m: &mut Media,
    frame: usize,
    sample: usize,
) -> Result<isize, String> {
    v.follow(m, frame, sample)
}
pub(crate) fn reach(v: &mut Video, m: &mut Media, time: f64) -> Result<(), String> {
    v.reach(m, time)
}
/// Read the rest of the file on another thread.
pub(crate) fn read_rest(v: &mut Video, stop: Arc<AtomicBool>) -> Option<Receiver<Facts>> {
    let q = v.quick.as_mut()?;
    q.stop = stop.clone();
    let path = q.path.clone();
    let (whole, facts) = rest(q.path.clone(), stop, move || {
        Media::wmv_whole(&path).ok_or("Invalid stream".into())
    })?;
    q.whole = Some(whole);
    Some(facts)
}
