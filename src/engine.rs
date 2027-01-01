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
#[cfg(test)]
pub(crate) mod tests;
use bear_player::{
    Card, Details, Facts, Media, Planes,
    font::Font,
    surround::{Full, Pcm, front},
    text::{Cue, extension},
};
use metadata::{cover_files, embedded_cover, extras, prepare, read_cover, slide_time};
pub(crate) use metadata::{for_export, for_preview};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::{
    collections::VecDeque,
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};
use validation::planes;
type OpenResult = Result<Playback, String>;
struct Request {
    /// An explicit foreground grant, never inherited by auxiliary readers.
    hardware: bool,
    page: Option<usize>,
    region: Option<[usize; 4]>,
    slide: f64,
    cancel: Arc<AtomicBool>,
    path: PathBuf,
    track: usize,
    reply: Sender<OpenResult>,
}
/// What a player wants of the graphics card, and what it got.
#[derive(Default)]
struct Wish {
    /// The colours that it converts.
    card: Card,
    decode: bool,
    #[cfg(any(windows, target_os = "linux"))]
    direct: bool,
    #[cfg(any(windows, target_os = "linux"))]
    slots: Option<Arc<slots::Slots>>,
    /// The one that decodes.
    device: Option<String>,
}
#[derive(Default)]
struct Image {
    #[cfg(any(windows, target_os = "linux"))]
    direct: Option<bear_player::DirectFrame>,
    // Released when the image leaves the queue or the seek is cancelled.
    #[cfg(any(windows, target_os = "linux"))]
    _slot: Option<slots::Slot>,
    info: Option<Arc<bear_player::FrameInfo>>,
    index: usize,
    field: Option<usize>,
    /// The colours, unless the pixels are RGB.
    planes: Option<Planes>,
    photo: Option<bear_player::Photo>,
    pixels: Vec<u8>,
}
/// What the decoder knows of the file from a chunk on, which may be more than
/// before.
struct Known {
    timeline: bear_player::Timeline,
    fps: f64,
    /// How many places the pictures before have moved on the timeline.
    moved: isize,
    captions: Option<Vec<Vec<Cue>>>,
}
impl Known {
    fn new(media: &mut Media, moved: isize) -> Self {
        Self {
            timeline: media.timeline.clone(),
            fps: media.fps,
            moved,
            captions: media.fresh_captions(),
        }
    }
}
/// How long the film is, and whether it was opened by a part, so that this
/// and the timeline may change.
struct Span {
    duration: f64,
    soon: bool,
}
struct Chunk {
    known: Option<Known>,
    recovered: u64,
    image: Option<Image>,
    pcm: Pcm,
    elapsed: Duration,
    last: bool,
}
type Output = Result<Chunk, Failure>;
struct Seek {
    delay: i64,
    time: f64,
    output: SyncSender<Output>,
}
struct Stop(Arc<AtomicBool>);
static WORKERS: AtomicUsize = AtomicUsize::new(0);
/// Counts the decoding threads that still hold a file.
pub struct Working;
impl Working {
    pub fn new() -> Self {
        WORKERS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}
impl Drop for Working {
    fn drop(&mut self) {
        WORKERS.fetch_sub(1, Ordering::SeqCst);
    }
}
/// Give the threads time to remove temporary files before the program ends.
pub fn settle() {
    let start = Instant::now();
    while WORKERS.load(Ordering::SeqCst) > 0 && start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(2))
    }
}
impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed)
    }
}
/// Player handle, decoder command queue and cancellation signal.
type PlaybackChannel = (Playback, Receiver<Seek>, Arc<AtomicBool>);

pub struct Playback {
    // Rust drops fields in declaration order. Signal the decoder before
    // releasing decoded frames, graphics resources and subtitle tracks.
    _stop: Stop,
    /// Stream properties and metadata that may be refined while playing.
    pub source: Description,
    pub output: PlaybackOutput,
    pub stats: PlaybackStats,
    tx: Sender<Seek>,
    rx: Receiver<Output>,
    queue: VecDeque<Image>,
    capacity: usize,
    origin: usize,
    end: bool,
    failure: Option<Failure>,
    pub replay: f32,
    pub delay: i32,
    pub timeline: bear_player::Timeline,
    pub fonts: Vec<Arc<Font>>,
    wish: Arc<Mutex<Wish>>,
    pub waiting: bool,
    metadata: metadata::Pending,
    /// The captions have changed since the player took them.
    pub fresh: bool,
}

#[derive(Default)]
pub struct PlaybackOutput {
    pub art: Option<Art>,
    pub shown: Option<usize>,
    pub info: Option<Arc<bear_player::FrameInfo>>,
    /// Per-frame source precision and optional opacity.
    pub photo: Option<bear_player::Photo>,
    pub first_field: Option<usize>,
    pub frames: Vec<Vec<u8>>,
    /// A GPU picture leaves the display byte slot empty.
    #[cfg(any(windows, target_os = "linux"))]
    pub direct: Option<bear_player::DirectFrame>,
    /// The colours of the picture, unless it is RGB.
    pub planes: Option<Planes>,
    pub samples: Pcm,
    /// Whether the sound has more than two channels.
    pub wide: bool,
}

#[derive(Default)]
pub struct PlaybackStats {
    pub dropped: u64,
    pub recovered: u64,
    pub decode_ms: f64,
    pub stalls: u64,
}
/// Only data needed by the presentation side. No decoder state crosses IPC.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Description {
    pub w: usize,
    pub h: usize,
    pub rate: u32,
    pub fps: f64,
    duration: f64,
    tracks: usize,
    pub live: bool,
    pub audio: bool,
    pub video: bool,
    pub still: bool,
    photo_depth: Option<u8>,
    pub photo_info: Vec<String>,
    pub pages: (usize, usize),
    pub photo_source: Option<(usize, usize)>,
    streamed: bool,
    pub chapters: Vec<(f64, String)>,
    pub languages: Vec<String>,
    captions: Vec<Vec<Cue>>,
    /// Stretches of time without data in the file.
    pub missing: Vec<(f64, f64)>,
    pub notice: Option<String>,
    /// Quarter turns to the right that the file asks for.
    pub turns: usize,
    /// Width of a pixel over its height.
    pub pixel: f64,
}
impl Description {
    fn new(m: &Media, still: bool) -> Self {
        let live = m.is_radio() || m.is_hls_live();
        Self {
            w: m.w,
            h: m.h,
            rate: m.rate,
            fps: m.fps,
            duration: if live { u32::MAX as f64 } else { m.duration() },
            tracks: m.audio_tracks(),
            live,
            audio: !m.samples.is_empty() || m.has_rtp_audio(),
            video: !m.frames.is_empty(),
            still,
            photo_depth: m.photo.as_ref().map(|p| p.depth),
            photo_info: m.photo_info().to_vec(),
            pages: m.photo_pages(),
            photo_source: m.photo_source(),
            streamed: m.is_streaming(),
            chapters: m.chapters().to_vec(),
            languages: m.languages().to_vec(),
            captions: m.subtitle_tracks().to_vec(),
            missing: m.missing().to_vec(),
            notice: m.notice().map(String::from),
            turns: m.turns(),
            pixel: m.pixel(),
        }
    }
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
        if let Some(image) = chunk.image {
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
pub struct Art {
    pub data: Vec<u8>,
    pub w: usize,
    pub h: usize,
}
