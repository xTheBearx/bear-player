// SDL stays on the main thread. One indexer coalesces pending opens and
// one decoder owns the active file, packet index and reference pictures.
use super::*;
pub(crate) mod isolated;
mod metadata;
mod producer;
#[cfg(test)]
mod tests;
use bear_player::{
    Card, Details, Facts, Planes,
    surround::{Full, Pcm, front},
};
pub(crate) use metadata::for_preview;
use metadata::{cover_files, embedded_cover, extras, prepare, read_cover, slide_time};
use producer::{planes, produce};
use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
#[cfg(test)]
pub(crate) use tests::exercise;
type OpenResult = Result<Playback, String>;
struct Request {
    slide: f64,
    cancel: Arc<AtomicBool>,
    path: PathBuf,
    track: usize,
    reply: Sender<OpenResult>,
}
#[derive(Default)]
pub struct Loader {
    pub interval: usize,
    cancel: Option<Arc<AtomicBool>>,
    queue: Option<Sender<Request>>,
    pending: Option<(Receiver<OpenResult>, usize, bool)>,
    /// What the last file is, whether it plays or not.
    details: Option<Arc<Details>>,
    report: Arc<Mutex<Option<Arc<Details>>>>,
}
impl Loader {
    pub fn seconds(&self) -> f64 {
        [5., 10., 15., 30., 1., 2., 3.][self.interval]
    }
    pub fn cancel(&mut self) {
        if let Some(flag) = self.cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.pending = None
    }
    pub fn details(&self) -> Option<&Details> {
        self.details.as_deref()
    }
    pub fn learn(&mut self, details: Details) {
        self.details = Some(Arc::new(details))
    }
    pub fn adopt_details(&mut self, from: &mut Self) {
        self.details = from.details.take();
    }
    pub fn clear_details(&mut self) {
        self.details = None;
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn open(&mut self, path: PathBuf, track: usize, restore: bool) {
        self.cancel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        let slide = self.seconds();
        let report = self.report.clone();
        let queue = self.queue.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<Request>();
            std::thread::spawn(move || {
                while let Ok(mut job) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        job = newer
                    }
                    // A failed open must not show details from a cancelled job.
                    *report.lock().unwrap() = None;
                    let result = std::panic::catch_unwind(|| {
                        if isolated::enabled() {
                            return isolated::load(&job, &report, true);
                        }
                        if crate::antivirus::enabled() {
                            if bear_player::network::remote(&job.path) {
                                return Err("Scanning requires a complete local file".into());
                            }
                            crate::antivirus::checked_file(&job.path, &job.cancel)?;
                        }
                        let cancel = job.cancel.clone();
                        let mut opened =
                            bear_player::open_interruptible(&job.path, job.track, cancel);
                        if !job.cancel.load(Ordering::Relaxed) {
                            let facts = bear_player::details(&job.path, opened.as_mut().ok());
                            *report.lock().unwrap() = Some(Arc::new(facts))
                        }
                        prepare(opened?, &job)
                    })
                    .map_err(|_| "Indexer failed".to_string())
                    .and_then(|r| r);
                    let _ = job.reply.send(result);
                }
            });
            tx
        });
        let (reply, rx) = mpsc::channel();
        let _ = queue.send(Request {
            slide,
            cancel,
            path,
            track,
            reply,
        });
        self.pending = Some((rx, track, restore));
    }
    pub fn reopen_pending(&mut self, path: &std::path::Path) {
        if let Some((_, track, restore)) = &self.pending {
            self.open(path.to_owned(), *track, *restore);
        }
    }
    pub fn poll(&mut self) -> Option<(OpenResult, usize, bool)> {
        let (rx, track, restore) = self.pending.as_ref()?;
        let result = match rx.try_recv() {
            Ok(v) => v,
            Err(TryRecvError::Empty) => return None,
            Err(_) => Err("Indexer disconnected".into()),
        };
        let event = (result, *track, *restore);
        self.details = self.report.lock().ok().and_then(|mut v| v.take());
        self.cancel();
        Some(event)
    }
}
/// What a player wants of the graphics card, and what it got.
#[derive(Default)]
struct Wish {
    /// The colours that it converts.
    card: Card,
    decode: bool,
    /// The one that decodes.
    device: Option<String>,
}
struct Image {
    info: Option<Arc<bear_player::FrameInfo>>,
    index: usize,
    field: Option<usize>,
    /// The colours, unless the pixels are RGB.
    planes: Option<Planes>,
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
type Output = Result<Chunk, String>;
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
pub struct Playback {
    _stop: Stop,
    tx: Sender<Seek>,
    rx: Receiver<Output>,
    queue: VecDeque<Image>,
    capacity: usize,
    origin: usize,
    duration: f64,
    tracks: usize,
    captions: Vec<Vec<Cue>>,
    pub shown: Option<usize>,
    pub info: Option<Arc<bear_player::FrameInfo>>,
    pub dropped: u64,
    pub recovered: u64,
    end: bool,
    failure: Option<String>,
    pub video: bool,
    pub live: bool,
    pub still: bool,
    pub art: Option<Art>,
    pub replay: f32,
    pub delay: i32,
    pub audio: bool,
    pub rate: u32,
    pub w: usize,
    pub h: usize,
    pub fps: f64,
    pub timeline: bear_player::Timeline,
    pub chapters: Vec<(f64, String)>,
    pub languages: Vec<String>,
    pub fonts: Vec<Arc<Font>>,
    pub first_field: Option<usize>,
    pub frames: Vec<Vec<u8>>,
    /// The colours of the picture, unless it is RGB.
    pub planes: Option<Planes>,
    wish: Arc<Mutex<Wish>>,
    pub samples: Pcm,
    /// Whether the sound has more than two channels.
    pub wide: bool,
    /// Stretches of time without data in the file.
    pub missing: Vec<(f64, f64)>,
    pub notice: Option<String>,
    /// Quarter turns to the right that the file asks for.
    pub turns: usize,
    /// Width of a pixel over its height.
    pub pixel: f64,
    pub decode_ms: f64,
    pub stalls: u64,
    pub waiting: bool,
    /// What becomes known once all of the file has been read.
    facts: Option<Receiver<Facts>>,
    learned: bool,
    /// The captions have changed since the player took them.
    pub fresh: bool,
    /// Fonts that the file brought.
    brought: usize,
    #[cfg(test)]
    streamed: bool,
}
/// Only data needed by the presentation side. No decoder state crosses IPC.
#[derive(serde::Serialize, serde::Deserialize)]
struct Description {
    w: usize,
    h: usize,
    rate: u32,
    fps: f64,
    duration: f64,
    tracks: usize,
    live: bool,
    audio: bool,
    video: bool,
    still: bool,
    streamed: bool,
    chapters: Vec<(f64, String)>,
    languages: Vec<String>,
    captions: Vec<Vec<Cue>>,
    missing: Vec<(f64, f64)>,
    notice: Option<String>,
    turns: usize,
    pixel: f64,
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
    fn channel(
        media: Description,
        timeline: bear_player::Timeline,
        fonts: Vec<Arc<Font>>,
    ) -> (Self, Receiver<Seek>, Arc<AtomicBool>) {
        let size = (media.w, media.h);
        let capacity = (48 * 1024 * 1024 / (size.0 * size.1 * 3).max(1)).clamp(1, 6);
        let (tx, commands) = mpsc::channel::<Seek>();
        let stop = Arc::new(AtomicBool::new(false));
        let state = Self {
            facts: None,
            learned: false,
            fresh: false,
            brought: fonts.len(),
            _stop: Stop(stop.clone()),
            tx,
            rx: mpsc::channel().1,
            capacity,
            origin: 0,
            queue: VecDeque::new(),
            live: media.live,
            duration: media.duration,
            tracks: media.tracks,
            captions: media.captions,
            shown: None,
            info: None,
            dropped: 0,
            recovered: 0,
            end: false,
            failure: None,
            video: media.video,
            still: media.still,
            art: None,
            replay: 0.,
            delay: 0,
            audio: media.audio,
            rate: media.rate,
            w: media.w,
            h: media.h,
            fps: media.fps,
            timeline,
            chapters: media.chapters,
            languages: media.languages,
            fonts,
            first_field: None,
            samples: Pcm::default(),
            wide: false,
            frames: vec![],
            planes: None,
            wish: Arc::default(),
            missing: media.missing,
            notice: media.notice,
            turns: media.turns,
            pixel: media.pixel,
            decode_ms: 0.,
            stalls: 0,
            waiting: true,
            #[cfg(test)]
            streamed: media.streamed,
        };
        (state, commands, stop)
    }

    pub fn new(mut media: Media) -> OpenResult {
        media.enable_recovery();
        let size = (media.w, media.h);
        let timeline = if media.is_hls_live() {
            Default::default()
        } else {
            media.timeline.clone()
        };
        let fonts = media
            .take_fonts()
            .into_iter()
            .filter_map(Font::from_bytes)
            .map(Arc::new)
            .collect();
        let (mut state, commands, stop) =
            Self::channel(Description::new(&media, false), timeline, fonts);
        let soon = media.partly();
        state.facts = media.read_rest(stop.clone());
        let (video, audio, duration) = (state.video, state.audio, state.duration);
        let wish = state.wish.clone();
        let working = Working::new();
        std::thread::Builder::new()
            .name("bear-decode".into())
            .stack_size(8 << 20)
            .spawn(move || {
                // The file is closed before the count goes down.
                let _working = working;
                let mut media = media;
                let mut span = Span { duration, soon };
                while let Ok(mut job) = commands.recv() {
                    while let Ok(newer) = commands.try_recv() {
                        job = newer
                    }
                    let has = (video, audio);
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        produce(&mut media, &job, (has, size), &mut span, &stop, &wish)
                    }));
                    let result = result.unwrap_or_else(|_| Err("The decoder failed".into()));
                    if let Err(e) = result {
                        let _ = job.output.send(Err(e));
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let live = state.live;
        state.live = false;
        state.seek(0.);
        state.live = live;
        Ok(state)
    }
    pub fn duration(&self) -> f64 {
        self.duration
    }
    fn sort_chapters(&mut self) {
        self.chapters.retain(|(t, _)| *t < self.duration);
        self.chapters.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.chapters.dedup_by(|a, b| a.0 == b.0)
    }
    /// What became known when all of the file had been read, once.
    pub fn learn(&mut self) -> Option<Facts> {
        let mut facts = match self.facts.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            other => other.ok(),
        };
        self.facts = None;
        if let Some(f) = &mut facts {
            self.learned = true;
            self.duration = f.duration;
            self.tracks = f.tracks;
            self.captions = std::mem::take(&mut f.captions);
            self.languages = std::mem::take(&mut f.languages);
            self.missing = std::mem::take(&mut f.missing);
            self.notice = f.notice.take();
            self.chapters.append(&mut f.chapters);
            self.sort_chapters();
            if f.fonts.len() > self.brought {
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
        self.tracks
    }
    pub fn subtitle_tracks(&self) -> &[Vec<Cue>] {
        &self.captions
    }
    #[cfg(test)]
    pub fn is_streaming(&self) -> bool {
        self.streamed
    }
    pub fn seek(&mut self, time: f64) {
        if self.live {
            return;
        }
        // Discard the receiver first: this also wakes a producer blocked on
        // a full queue. No old frame can enter the replacement channel.
        let (output, rx) = mpsc::sync_channel(self.capacity);
        self.rx = rx;
        self.origin = (time * self.rate as f64) as usize;
        self.queue.clear();
        self.samples.clear();
        self.wide = false;
        self.frames.clear();
        self.planes = None;
        self.shown = None;
        self.end = false;
        self.failure = None;
        self.waiting = true;
        let _ = self.tx.send(Seek {
            time,
            output,
            delay: self.delay as i64 * self.rate as i64 / 1000,
        });
    }
    pub fn buffered(&self) -> usize {
        self.queue.len()
    }
    pub fn bytes(&self) -> usize {
        let queue = self.queue.iter().map(|image| &image.pixels);
        let pixels: usize = self.frames.iter().chain(queue).map(Vec::len).sum();
        pixels + self.samples.bytes()
    }
    pub fn sample(&self, index: usize) -> Option<[f32; 2]> {
        self.samples.get(index.checked_sub(self.origin)?).copied()
    }
    /// The channels of a sample in the order of WAVE files: all of them, or
    /// else the stereo mix in front.
    pub fn channels(&self, index: usize, wide: bool) -> Option<Full> {
        let i = index.checked_sub(self.origin)?;
        self.samples
            .full(i)
            .filter(|_| wide)
            .or_else(|| self.samples.get(i).copied().map(front))
    }
    /// Pictures may come with the colours they were stored in, for this card
    /// to convert. One that is there already is converted if it is not able.
    pub fn keep_planes(&mut self, card: Card) {
        self.wish.lock().unwrap().card = card;
        if let Some(planes) = self.planes.take_if(|p| !p.fits(card))
            && let Some(data) = self.frames.first_mut()
            && let Some(rgb) = planes.rgb(data, self.w, self.h)
        {
            *data = rgb
        }
    }
    /// Let the graphics card decode the video if it can.
    pub fn decode_on_card(&mut self, on: bool) {
        self.wish.lock().unwrap().decode = on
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
        let played = (time * self.rate as f64) as usize;
        self.receive_pending(played)?;
        let target = self.timeline.frame(time, self.fps);
        self.show_through(target);
        // A picture that is a little ahead of the time stays. It does not come
        // again, so waiting for the one before it would never end.
        let ready = (!self.video || self.shown >= Some(target) || self.end && self.shown.is_some())
            && (!self.audio || self.sample(played).is_some() || self.end);
        if !ready && let Some(e) = self.failure.take() {
            return Err(e);
        }
        if !ready && !self.waiting {
            self.stalls += 1
        }
        self.waiting = !ready;
        // If the sound is not there yet, the caller goes back to the time
        // before and needs what is there from then on.
        let first = (audible.min(time) * self.rate as f64) as usize;
        let consumed = first.saturating_sub(self.origin).min(self.samples.len());
        if ready && consumed >= 4096 {
            self.samples.remove_front(consumed);
            self.origin += consumed
        }
        Ok(ready)
    }

    fn receive_pending(&mut self, played: usize) -> Result<(), String> {
        while self.failure.is_none()
            && !self.end
            && self.queue.len() < self.capacity
            && self.origin + self.samples.len() < played + 32768
        {
            let chunk = match self.rx.try_recv() {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => {
                    self.failure = Some(e);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(_) => return Err("Decode worker stopped unexpectedly".into()),
            };
            self.accept(chunk);
        }
        Ok(())
    }

    fn accept(&mut self, mut chunk: Chunk) {
        if let Some(Known {
            timeline,
            fps,
            moved,
            captions,
        }) = chunk.known
        {
            (self.timeline, self.fps) = (timeline, fps);
            // Those of the whole file are better.
            if let Some(captions) = captions.filter(|_| !self.learned) {
                self.captions = captions;
                self.fresh = true
            }
            let queued = self.queue.iter_mut().map(|image| &mut image.index);
            for i in queued.chain(&mut self.shown) {
                *i = i.saturating_add_signed(moved)
            }
        }
        self.wide |= chunk.pcm.wide();
        self.samples.append(&mut chunk.pcm);
        self.recovered = chunk.recovered;
        self.decode_ms = chunk.elapsed.as_secs_f64() * 1000.;
        if let Some(image) = chunk.image {
            self.queue.push_back(image)
        }
        self.end = chunk.last;
        if self.live && self.end {
            self.duration = if self.video {
                self.queue
                    .back()
                    .map(|im| im.index)
                    .or(self.shown)
                    .map_or(0., |i| (i + 1) as f64 / self.fps)
            } else {
                (self.origin + self.samples.len()) as f64 / self.rate as f64
            }
        }
    }
    fn show_through(&mut self, target: usize) {
        while self
            .queue
            .front()
            .is_some_and(|image| image.index <= target)
        {
            let image = self.queue.pop_front().unwrap();
            if let Some(last) = self.shown {
                self.dropped += image.index.saturating_sub(last + 1) as u64;
            }
            self.info = image.info;
            self.shown = Some(image.index);
            self.first_field = image.field;
            self.planes = image.planes;
            self.frames = vec![image.pixels];
        }
    }
}
pub struct Art {
    pub data: Vec<u8>,
    pub w: usize,
    pub h: usize,
}
