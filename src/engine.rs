// SDL stays on the main thread. One indexer coalesces pending opens and
// one decoder owns the active file, packet index and reference pictures.
#[cfg(any(windows, target_os = "linux"))]
mod direct;
pub(crate) use crate::playback_failure::Failure;
pub(crate) mod isolated;
mod metadata;
mod pictures;
mod playback;
mod producer;
mod slides;
#[cfg(any(windows, target_os = "linux"))]
mod slots;
mod startup;
#[cfg(test)]
#[path = "../tests/photos/mod.rs"]
pub(crate) mod test_photos;
mod validation;
pub use slides::SLIDE_SECONDS;
pub(crate) use startup::{Ahead, Loader};
mod state;
#[cfg(test)]
pub(crate) mod tests;
use bear_player::{
    Card, Facts, Media,
    font::Font,
    surround::{Full, Pcm, front},
    text::Cue,
};
#[cfg(test)]
use metadata::slide_time;
use state::{
    Chunk, Image, Known, OpenResult, Pending, PlaybackChannel, Request, Seek, Span, Stop, Wish,
};
pub use state::{Description, Playback, PlaybackOutput, PlaybackStats, Working, settle};
#[cfg(test)]
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, atomic::AtomicBool};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use validation::planes;

pub(crate) fn for_preview(path: &std::path::Path) -> OpenResult {
    isolated::load(&Request::preview(path), &Mutex::default(), false)
}
/// Apply the playback scanner and decoder restrictions to clip exports.
pub(crate) fn for_export(
    path: &std::path::Path,
    track: usize,
    cancel: Arc<AtomicBool>,
) -> OpenResult {
    let job = Request {
        track,
        cancel,
        ..Request::preview(path)
    };
    isolated::load(&job, &Mutex::default(), false)
}

impl Playback {
    pub fn duration(&self) -> f64 {
        self.source.duration
    }
    fn sort_chapters(&mut self) {
        self.source
            .chapters
            .retain(|(t, _)| *t < self.source.duration);
        self.source.chapters.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.source.chapters.dedup_by(|a, b| a.0 == b.0)
    }
    /// What became known when all of the file had been read, once.
    pub fn learn(&mut self) -> Option<Facts> {
        self.receive_extras();
        let mut facts = match self.metadata.facts.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            other => other.ok(),
        };
        self.metadata.facts = None;
        if let Some(f) = &mut facts {
            self.metadata.learned = true;
            self.source.duration = f.duration;
            self.source.tracks = f.tracks;
            self.source.captions = std::mem::take(&mut f.captions);
            self.source.languages = std::mem::take(&mut f.languages);
            self.source.missing = std::mem::take(&mut f.missing);
            self.source.notice = f.notice.take();
            self.source.chapters.append(&mut f.chapters);
            self.sort_chapters();
            if f.fonts.len() > self.metadata.brought {
                let fonts = std::mem::take(&mut f.fonts).into_iter();
                self.fonts = fonts.filter_map(Font::from_bytes).map(Arc::new).collect()
            }
            self.fresh = true
        }
        facts
    }
    pub fn origin(&self) -> usize {
        self.origin
    }
    pub fn audio_tracks(&self) -> usize {
        self.source.tracks
    }
    pub fn subtitle_tracks(&self) -> &[Vec<Cue>] {
        &self.source.captions
    }
    #[cfg(test)]
    pub fn is_streaming(&self) -> bool {
        self.metadata.streamed
    }
    pub fn seek(&mut self, time: f64) {
        if self.source.live {
            return;
        }
        // Discard the receiver first: this also wakes a producer blocked on
        // a full queue. No old frame can enter the replacement channel.
        let (output, rx) = mpsc::sync_channel(self.capacity);
        self.rx = rx;
        self.origin = (time * self.source.rate as f64) as usize;
        self.queue.clear();
        self.output.samples.clear();
        self.output.wide = false;
        self.output.frames.clear();
        #[cfg(any(windows, target_os = "linux"))]
        {
            self.output.direct = None;
        }
        self.output.planes = None;
        self.output.photo = None;
        self.output.shown = None;
        self.output.info = None;
        self.end = false;
        self.failure = None;
        self.waiting = true;
        let _ = self.tx.send(Seek {
            time,
            output,
            delay: self.delay as i64 * self.source.rate as i64 / 1000,
        });
    }
    pub fn buffered(&self) -> usize {
        self.queue.len()
    }
    pub fn sample(&self, index: usize) -> Option<[f32; 2]> {
        self.output
            .samples
            .get(index.checked_sub(self.origin)?)
            .copied()
    }
    /// The channels of a sample in the order of WAVE files: all of them, or
    /// else the stereo mix in front.
    pub fn channels(&self, index: usize, wide: bool) -> Option<Full> {
        let i = index.checked_sub(self.origin)?;
        self.output
            .samples
            .full(i)
            .filter(|_| wide)
            .or_else(|| self.output.samples.get(i).copied().map(front))
    }
    /// Return true when playback must request a fresh copy of this picture.
    pub fn inspect_frames(&mut self, enabled: bool) -> bool {
        if !self.source.video || self.source.still {
            return false;
        }
        let mut wish = self.wish.lock().unwrap();
        let old = std::mem::replace(&mut wish.inspect, enabled);
        if old && !enabled {
            self.output.info = None;
            for queued in &mut self.queue {
                queued.info = None;
            }
        }
        enabled && !old && !self.source.live
    }
    /// Pictures may come with the colours they were stored in, for this card
    /// to convert. One that is there already is converted if it is not able.
    pub fn keep_planes(&mut self, card: Card) {
        self.wish.lock().unwrap().card = card;
        if let Some(planes) = self.output.planes.take_if(|p| !p.fits(card))
            && let Some(data) = self.output.frames.first_mut()
            && let Some(rgb) = planes.rgb(data, self.source.w, self.source.h)
        {
            *data = rgb
        }
    }
    /// Report the decoder that produced this item, even after policy changes.
    pub fn isolated(&self) -> bool {
        self.metadata.isolated
    }

    /// Let the graphics card decode the video if it can.
    pub fn decode_on_card(&mut self, on: bool) {
        self.wish.lock().unwrap().decode = on && !self.isolated()
    }
    /// The graphics card that decoded the last picture, if one did.
    pub fn device(&self) -> Option<String> {
        self.wish.lock().unwrap().device.clone()
    }
    pub fn poll(&mut self, time: f64) -> Result<bool, String> {
        self.poll_retaining(time, time)
    }
    /// Buffer ahead of the mix cursor, keeping PCM back to the audible time.
    pub fn poll_retaining(&mut self, time: f64, audible: f64) -> Result<bool, String> {
        Ok(self.poll_frames(time, audible)?)
    }
    pub(crate) fn frame_ready(&mut self, time: f64) -> Result<bool, Failure> {
        self.poll_frames(time, time)
    }
    fn ready_for(&self, target: usize, played: usize) -> bool {
        // A picture that is a little ahead of the time stays. It does not come
        // again, so waiting for the one before it would never end.
        (!self.source.video
            || self.output.shown >= Some(target)
            || self.end && self.output.shown.is_some())
            && (!self.source.audio || self.sample(played).is_some() || self.end)
    }

    fn poll_frames(&mut self, time: f64, audible: f64) -> Result<bool, Failure> {
        let played = (time * self.source.rate as f64) as usize;
        self.receive_pending(played)?;
        let target = self.timeline.frame(time, self.source.fps);
        self.show_through(target);
        let ready = self.ready_for(target, played);
        if !ready && let Some(e) = self.failure.take() {
            return Err(e);
        }
        if !ready && !self.waiting {
            self.stats.stalls += 1
        }
        self.waiting = !ready;
        // If the sound is not there yet, the caller goes back to the time
        // before and needs what is there from then on.
        let first = (audible.min(time) * self.source.rate as f64) as usize;
        let consumed = first
            .saturating_sub(self.origin)
            .min(self.output.samples.len());
        if ready && consumed >= 4096 {
            self.output.samples.remove_front(consumed);
            self.origin += consumed
        }
        Ok(ready)
    }

    fn receive_pending(&mut self, played: usize) -> Result<(), Failure> {
        while self.failure.is_none()
            && !self.end
            && self.queue.len() < self.capacity
            && self.origin + self.output.samples.len() < played + 32768
        {
            let chunk = match self.rx.try_recv() {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => {
                    self.failure = Some(e);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(_) => {
                    let message = "Decode worker stopped unexpectedly";
                    return Err(Failure::Stopped(message.into()));
                }
            };
            self.accept(chunk);
        }
        Ok(())
    }

    fn timeline_update(&mut self, known: Known) {
        (self.timeline, self.source.fps) = (known.timeline, known.fps);
        // Prefer the captions of the whole file when available.
        if let Some(new) = known.captions.filter(|_| !self.metadata.learned) {
            self.source.captions = new;
            self.fresh = true
        }
        let queued = self.queue.iter_mut().map(|image| &mut image.index);
        for i in queued.chain(&mut self.output.shown) {
            *i = i.saturating_add_signed(known.moved)
        }
    }

    fn accept(&mut self, mut chunk: Chunk) {
        if let Some(known) = chunk.known {
            self.timeline_update(known);
        }
        self.output.wide |= chunk.pcm.wide();
        self.output.samples.append(&mut chunk.pcm);
        self.stats.recovered = chunk.recovered;
        self.stats.decode_ms = chunk.elapsed.as_secs_f64() * 1000.;
        if let Some(mut image) = chunk.image {
            // A late reply may have left the worker before the inspector closed.
            if image.info.is_some() && !self.wish.lock().unwrap().inspect {
                image.info = None;
            }
            self.queue.push_back(image)
        }
        self.end = chunk.last;
        if self.source.live && self.end {
            self.source.duration = if self.source.video {
                self.queue
                    .back()
                    .map(|im| im.index)
                    .or(self.output.shown)
                    .map_or(0., |i| (i + 1) as f64 / self.source.fps)
            } else {
                (self.origin + self.output.samples.len()) as f64 / self.source.rate as f64
            }
        }
    }
}
