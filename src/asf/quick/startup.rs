//! Establish the shared ASF timeline and sample it for seek support.
use super::Quick;
use crate::{
    asf::{Film, HEADER, Parser},
    demux::{Holes, Input},
    movie::whole_name,
    short,
    system::MediaFile as File,
};
use std::{path::Path, sync::Arc};

fn start(path: &Path, least: u64) -> Option<(Input, Film, usize)> {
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
    Some((input, film, tag))
}

impl Quick {
    /// Read enough of both tracks to establish the start and seek policy.
    pub(super) fn open(path: &Path, least: u64) -> Option<Self> {
        let (input, film, tag) = start(path, least)?;
        let mut q = Self {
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
        let first = q.prime()?;
        // These begin at any place without the sound before it.
        let free = matches!(tag, 1 | 3 | 6 | 7 | 0x50 | 0x55 | 0x161 | 0x2000);
        q.survey(first, free)?;
        Some(q)
    }
}
fn cut_start(p: &Option<Parser>) -> Option<Option<usize>> {
    p.as_ref().map(Parser::audio_start)
}
impl Quick {
    fn prime(&mut self) -> Option<usize> {
        let mut first = None;
        while first.is_none_or(|t| self.film.last() < Some(t + 3000)) {
            if !self.film.advance(&mut self.input)? {
                return None;
            }
            first = first.or(self.film.last())
        }
        // Sound that begins later would be taken for missing.
        let parts = [&self.film.video, &self.film.audio];
        if parts.into_iter().flatten().any(|p| p.complete.1 == 0) {
            return None;
        }
        // The origin is that of the whole file, as both tracks have begun.
        let heard = match cut_start(&self.film.audio) {
            Some(t) => Some(t?),
            None => None,
        };
        let seen = self.film.video.as_ref()?.first_ms?;
        self.origin = heard.map_or(seen, |t| t.min(seen));
        first
    }

    fn last_time(end: &Film, last_ms: usize) -> f64 {
        // The last picture stays for a while.
        let step = end.video.as_ref().and_then(|p| {
            let v = p.pictures.as_ref()?;
            let n = v.len().checked_sub(1).filter(|&n| n > 0)?;
            Some((v[n].1.checked_sub(v[0].1)?) as f64 / n as f64)
        });
        let seen = end.video.as_ref().map_or(0, |p| p.last_ms) as f64 + step.unwrap_or(40.);
        seen.max(last_ms as f64)
    }
    /// Find the length and whether the times rise all through the file.
    fn survey(&mut self, first: usize, free: bool) -> Option<()> {
        let (film, place, last) = (&self.film, self.film.place(), self.film.last()?);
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
        let end = Self::last_time(&end, last_ms);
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
}
