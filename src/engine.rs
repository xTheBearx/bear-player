// SDL stays on the main thread. One indexer coalesces pending opens and
// one decoder owns the active file, packet index and reference pictures.
use super::*;
pub(crate) mod isolated;
use bear_player::{
    Card, Details, Facts, Planes,
    surround::{Full, Pcm, front},
};
use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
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
        while self.failure.is_none()
            && !self.end
            && self.queue.len() < self.capacity
            && self.origin + self.samples.len() < played + 32768
        {
            let mut chunk = match self.rx.try_recv() {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => {
                    self.failure = Some(e);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(_) => return Err("Decode worker stopped unexpectedly".into()),
            };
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
        let target = self.timeline.frame(time, self.fps);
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
}
/// The colours of a picture, unless it is RGB. What follows relies on the size
/// of the picture, and the graphics card reads it without looking.
fn planes(pixels: &[u8], (w, h): (usize, usize)) -> Result<Option<Planes>, String> {
    let planes = Planes::read(pixels, w, h);
    if planes.is_none() && pixels.len() != w * h * 3 {
        return Err("A picture does not have the size of the video".into());
    }
    Ok(planes)
}
fn produce(
    media: &mut Media,
    job: &Seek,
    ((video, audio), size): ((bool, bool), (usize, usize)),
    known: &mut Span,
    stop: &Arc<AtomicBool>,
    wish: &Mutex<Wish>,
) -> Result<(), String> {
    if media.is_radio() && video {
        for index in 0.. {
            let start = Instant::now();
            media.keep_planes(wish.lock().unwrap().card);
            let image = match media.next_rtp_frame()? {
                Some(pixels) => Some(Image {
                    index,
                    info: media.info.clone(),
                    field: media.first_field,
                    planes: planes(&pixels, size)?,
                    pixels,
                }),
                None => None,
            };
            let last = image.is_none();
            let pcm = if audio && !last {
                let boundary =
                    |i: usize| (i as f64 * media.rate as f64 / media.fps).round() as usize;
                let n = boundary(index + 1) - boundary(index);
                if n > media.rate as usize * 2 {
                    return Err("Invalid RTP video interval".into());
                }
                media.rtp_audio(n)?.into()
            } else {
                Pcm::default()
            };
            if job
                .output
                .send(Ok(Chunk {
                    known: None,
                    image,
                    pcm,
                    recovered: 0,
                    elapsed: start.elapsed(),
                    last,
                }))
                .is_err()
                || last
            {
                return Ok(());
            }
        }
    }
    if media.is_radio() {
        loop {
            let start = Instant::now();
            let next = media.radio_packet()?;
            let last = next.is_none();
            let chunk = Chunk {
                known: None,
                recovered: 0,
                image: None,
                pcm: next.unwrap_or_default(),
                elapsed: start.elapsed(),
                last,
            };
            if job.output.send(Ok(chunk)).is_err() || last {
                return Ok(());
            }
        }
    }
    let live = media.is_hls_live();
    let mut base = 0;
    loop {
        let pending = if live {
            Some(media.prefetch_hls(stop.clone())?)
        } else {
            None
        };
        let duration = if live && video {
            media.segment_frames() as f64 / media.fps
        } else if live {
            media.duration()
        } else {
            known.duration
        };
        if live {
            media.timeline = Default::default();
        }
        // One segment of a live stream is complete.
        let mut segment = Span {
            duration,
            soon: false,
        };
        let span = if live { &mut segment } else { &mut *known };
        let sent = produce_segment(
            media,
            (video, audio),
            size,
            span,
            job.time,
            job.delay,
            base,
            live,
            wish,
            |chunk| Ok(job.output.send(Ok(chunk)).is_ok()),
        )?;
        if !sent || !live {
            return Ok(());
        }
        base += media.segment_frames();
        if let Some(next) = pending
            .unwrap()
            .join()
            .map_err(|_| "Segment worker failed")??
        {
            *media = next;
            continue;
        }
        let _ = job.output.send(Ok(Chunk {
            known: None,
            recovered: 0,
            image: None,
            pcm: Pcm::default(),
            elapsed: Duration::ZERO,
            last: true,
        }));
        return Ok(());
    }
}

#[allow(clippy::too_many_arguments)]
fn produce_segment(
    media: &mut Media,
    (video, audio): (bool, bool),
    size: (usize, usize),
    span: &mut Span,
    time: f64,
    delay: i64,
    base: usize,
    live: bool,
    wish: &Mutex<Wish>,
    mut emit: impl FnMut(Chunk) -> Result<bool, String>,
) -> Result<bool, String> {
    if media.partly() {
        media.reach(time)?;
        span.duration = media.duration()
    }
    let rate = media.rate as f64;
    let mut position = time;
    let mut sample = (position * rate) as usize;
    let mut frame = media.timeline.frame(position, media.fps);
    let mut need_image = video;
    // The last one may never have arrived.
    let mut news = span.soon.then(|| Known::new(media, 0));
    loop {
        let start = Instant::now();
        if media.partly() {
            let late = (-delay).max(0) as usize;
            let moved = media.follow(frame, sample + late)?;
            frame = frame.saturating_add_signed(moved);
            news = Some(Known::new(media, moved));
            span.duration = media.duration()
        }
        let duration = span.duration;
        let image = if need_image {
            let Wish { card, decode, .. } = *wish.lock().unwrap();
            media.keep_planes(card);
            media.decode_on_card(decode);
            media.prepare(frame)?;
            let device = media.decoding_device();
            wish.lock().unwrap().device = device;
            let index = frame.saturating_sub(media.origin()).min(
                media
                    .frames
                    .len()
                    .checked_sub(1)
                    .ok_or("Missing video frame")?,
            );
            Some(Image {
                index: base + frame,
                info: media.info.clone(),
                field: media.first_field,
                planes: planes(&media.frames[index], size)?,
                // Fixed-stride Y4M can always reload the same frame on a seek.
                pixels: if media.is_streaming()
                    && media.frames.len() == 1
                    && !audio
                    && media.fixed_video()
                {
                    media.frames.pop().unwrap()
                } else {
                    media.frames[index].clone()
                },
            })
        } else {
            None
        };
        let next_frame = if video {
            media.timeline.start(frame + 1, media.fps)
        } else {
            duration
        };
        let mut until = next_frame.min(duration);
        if audio {
            until = until.min((sample + 4096) as f64 / rate)
        }
        let mut pcm = Pcm::default();
        if audio {
            let end = ((until * rate).ceil() as usize).min(sample + 4096);
            while sample < end {
                let source = sample as i64 - delay;
                if source < 0 || source as f64 >= duration * rate {
                    pcm.push([0.; 2])
                } else {
                    let pair = media.sample(source as usize)?;
                    match media.full(source as usize) {
                        Some(all) => pcm.push_full(pair, all),
                        None => pcm.push(pair),
                    }
                }
                sample += 1;
            }
        }
        let last = until >= duration;
        let chunk = Chunk {
            known: news.take(),
            recovered: media.recovered,
            image,
            pcm,
            elapsed: start.elapsed(),
            last: last && !live,
        };
        if !emit(chunk)? {
            return Ok(false);
        }
        if last {
            return Ok(true);
        }
        position = until;
        need_image = video && position >= next_frame;
        if need_image {
            frame += 1
        }
    }
}

#[test]
fn random_seeks_supersede_prefetch() {
    let mut raw = b"YUV4MPEG2 W2 H2 F25:1 Cmono\n".to_vec();
    for y in 16..216u8 {
        raw.extend_from_slice(b"FRAME\n");
        raw.extend_from_slice(&[y; 4]);
    }
    let source = Media::decode(&raw).unwrap();
    let expected = source.frames.clone();
    let mut session = Playback::new(source).unwrap();
    let mut seed = 1337u32;
    let start = Instant::now();
    for _ in 0..2000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let index = seed as usize % 200;
        let t = index as f64 / 25.;
        session.seek(0.);
        session.seek(t);
        while !session.poll(t).unwrap() {
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::yield_now();
        }
        assert_eq!(session.frames[0], expected[index]);
        assert!(session.buffered() <= 6);
    }
}
pub struct Art {
    pub data: Vec<u8>,
    pub w: usize,
    pub h: usize,
}
/// Everything else that a player needs of an open file.
fn slide_time(m: &mut Media, path: &std::path::Path, seconds: f64) -> bool {
    let still = matches!(
        extension(path).as_str(),
        "bmp" | "gif" | "png" | "jpg" | "jpeg"
    ) && m.frames.len() == 1
        && !m.is_streaming();
    if still {
        m.timeline = Default::default();
        m.fps = 1. / seconds;
    }
    still
}
fn prepare(mut m: Media, job: &Request) -> OpenResult {
    let still = slide_time(&mut m, &job.path, job.slide);
    let mut state = Playback::new(m)?;
    state.still = still;
    if state.audio && !state.video {
        state.art = embedded_cover(&job.path).or_else(|| {
            if bear_player::network::remote(&job.path) || crate::antivirus::enabled() {
                return None;
            }
            cover_files(&job.path).find_map(|p| read_cover(bear_player::system::open(&p).ok()?))
        });
    }
    state.replay = crate::dsp::replay_db(&job.path).unwrap_or(0.);
    Ok(extras(state, &job.path))
}
fn extras(mut state: Playback, source: &std::path::Path) -> Playback {
    static FALLBACK: std::sync::OnceLock<Option<Arc<Font>>> = std::sync::OnceLock::new();
    if let Some(f) = FALLBACK.get_or_init(|| {
        for path in std::env::var_os("BEAR_SUBTITLE_FONT")
            .map(PathBuf::from)
            .into_iter()
            .chain([
                PathBuf::from("C:/Windows/Fonts/arial.ttf"),
                PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf"),
            ])
        {
            if let Ok(raw) = fs::read(path)
                && let Some(font) = Font::from_bytes(raw)
            {
                return Some(Arc::new(font));
            }
        }
        None
    }) {
        state.fonts.push(f.clone());
    }
    let path = source.with_extension("chapters");
    if let Ok(s) = bear_player::system::read_text(&path, (1 << 20) - 1) {
        state.chapters.extend(bear_player::chapters::sidecar(&s));
    }
    state.sort_chapters();
    state
}
pub(crate) fn for_preview(path: &std::path::Path) -> OpenResult {
    let job = Request {
        slide: 5.,
        cancel: Arc::default(),
        path: path.to_owned(),
        track: 0,
        reply: mpsc::channel().0,
    };
    isolated::load(&job, &Mutex::default(), false)
}
fn read_cover(file: fs::File) -> Option<Art> {
    use std::io::Read;
    let mut data = Vec::new();
    file.take((8 << 20) + 1).read_to_end(&mut data).ok()?;
    if data.len() > 8 << 20 {
        return None;
    }
    image(&data)
}
fn image(bytes: &[u8]) -> Option<Art> {
    if !bytes.starts_with(b"\x89PNG")
        && !bytes.starts_with(&[255, 216, 255])
        && !bytes.starts_with(b"BM")
    {
        return None;
    }
    let mut m = Media::decode(bytes)?;
    Some(Art {
        w: m.w,
        h: m.h,
        data: m.frames.pop()?,
    })
}
fn embedded_cover(path: &std::path::Path) -> Option<Art> {
    use std::io::Read;
    let mut f = bear_player::system::MediaFile::open(path).ok()?;
    let mut head = [0; 10];
    if f.read_exact(&mut head).is_ok() && (head.starts_with(b"ID3") || head.starts_with(b"fLaC")) {
        let mut data = head.to_vec();
        let limit = if head.starts_with(b"ID3") {
            head[6..]
                .iter()
                .fold(0u64, |a, &v| 128 * a + (v & 127) as u64)
        } else {
            4 << 20
        };
        f.take(limit.min(8 << 20)).read_to_end(&mut data).ok()?;
        let offset = if head.starts_with(b"ID3") {
            data.windows(4).position(|s| s == b"APIC")
        } else {
            Some(4)
        };
        if let Some(n) = offset
            && let Some(i) = data[n..]
                .windows(3)
                .position(|s| s == [255, 216, 255] || s == b"\x89PN")
            && let Some(art) = image(&data[n + i..])
        {
            return Some(art);
        }
    }
    None
}
fn cover_files(path: &std::path::Path) -> impl Iterator<Item = PathBuf> + '_ {
    [
        "cover.jpg",
        "cover.png",
        "folder.jpg",
        "folder.png",
        "cover.bmp",
        "Folder.jpg",
    ]
    .into_iter()
    .map(|name| path.with_file_name(name))
    .filter(|file| {
        file.symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 8 << 20)
    })
}

#[test]
#[ignore = "loopback HTTPS server supplied by tests/network.py"]
fn live_segments() {
    let url = std::env::var_os("BEAR_HLS").unwrap();
    let file = std::env::var_os("BEAR_EXPECT").unwrap();
    let mut expected = Media::playback(std::path::Path::new(&file)).unwrap();
    let m = Media::playback_track(std::path::Path::new(&url), 0).unwrap();
    assert!(m.is_hls_live());
    let mut p = Playback::new(m).unwrap();
    let start = Instant::now();
    for i in 0..50 {
        let time = i as f64 / 25.;
        while !p.poll(time).unwrap() {
            assert!(start.elapsed().as_secs() < 20);
            std::thread::sleep(Duration::from_millis(2))
        }
        assert_eq!(p.shown, Some(i));
        expected.prepare(i).unwrap();
        assert!(p.frames[0] == expected.frames[0], "segment frame {i}");
        assert!(p.sample(i * 1920).is_some());
        if i == 15 {
            p.seek(0.);
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(p.shown, Some(i))
        }
    }
    while !p.end {
        p.poll(1.999).unwrap();
        assert!(start.elapsed().as_secs() < 20);
        std::thread::sleep(Duration::from_millis(2))
    }
    assert_eq!(p.dropped, 0);
    assert!((p.duration() - 2.).abs() < 0.001);
    drop(p);
    settle()
}
#[test]
#[ignore = "local network server"]
fn cancel_hls() {
    let url = std::env::var_os("BEAR_HLS").unwrap();
    let (mut player, _canvas, _ctx, _font) = initialize().unwrap();
    player.list.push(url.into());
    player.start(0, false);
    for attempt in 0..2 {
        if attempt > 0 {
            player.key(K::Space);
        }
        player.wait_ready();
        let media = player.media.as_ref().unwrap();
        assert!(media.live && player.playing && !player.stopped);
        let flag = media._stop.0.clone();
        player.tick(0.01).unwrap();
        player.key(K::Space);
        assert!(!player.playing && player.media.is_some());
        assert!(!flag.load(Ordering::Relaxed));
        player.key(K::S);
        assert!(player.media.is_none() && player.stopped && !player.playing);
        assert_eq!(player.queued(), 0);
        let now = Instant::now();
        while Arc::strong_count(&flag) > 1 {
            assert!(now.elapsed().as_secs() < 4);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(flag.load(Ordering::Relaxed));
    }
}

#[test]
#[ignore = "loopback RTP sender from tests/network.py"]
fn video_rtp() {
    let addr = std::env::var_os("BEAR_RTP").unwrap();
    let file = std::env::var_os("BEAR_EXPECT").unwrap();
    let expected = Media::open(std::path::Path::new(&file)).unwrap();
    let m = Media::playback_track(std::path::Path::new(&addr), 0).unwrap();
    let mut p = Playback::new(m).unwrap();
    let offset = std::env::var("BEAR_DUAL")
        .unwrap_or_default()
        .parse::<i32>()
        .unwrap_or_default();
    let dual = offset != 0;
    assert!(p.video && p.live && p.audio == dual);
    let now = Instant::now();
    for (i, frame) in expected.frames.iter().enumerate() {
        while !p.poll(i as f64 / 25.).unwrap() {
            assert!(now.elapsed().as_secs() < 10);
            std::thread::sleep(Duration::from_millis(2))
        }
        assert_eq!(p.shown, Some(i));
        assert!(p.frames[0] == *frame, "RTP picture {i}");
        if dual {
            assert_eq!(p.rate, 8000);
            for j in 0..320 {
                let value = (i + usize::from(j >= 160) + usize::from(offset < 0)) as f32 / 8.;
                assert_eq!(
                    p.sample(i * 320 + j),
                    Some([value; 2]),
                    "audio at frame {i}, sample {j}"
                )
            }
        }
    }
    assert_eq!(p.dropped, 0);
}

/// The clock goes back a little when the sound at a new time is not there
/// yet. The picture and the sound before it do not come again.
#[test]
fn clock_steps_back_behind_a_picture() {
    let mut raw = b"YUV4MPEG2 W2 H2 F1:1 Cmono\n".to_vec();
    for y in 16..20u8 {
        raw.extend_from_slice(b"FRAME\n");
        raw.extend_from_slice(&[y; 4]);
    }
    let mut source = Media::decode(&raw).unwrap();
    source.rate = 192000;
    source.samples = vec![[0.5; 2]; 4 * 192000].into();
    let mut p = Playback::new(source).unwrap();
    let start = Instant::now();
    while !p.poll(0.).unwrap() {
        std::thread::sleep(Duration::from_millis(1))
    }
    let (mut time, mut refused) = (0., 0);
    while time < 3.7 {
        let next = time + 0.29;
        if p.poll(next).unwrap() {
            time = next
        } else {
            refused += 1;
            assert!(p.poll(time).unwrap(), "{time} is lost after {next}")
        }
        assert!(start.elapsed() < Duration::from_secs(5), "waits for {next}")
    }
    assert!(refused > 0)
}

/// A decoder that gives up costs a moment of the film and not the rest of it.
#[cfg(test)]
pub fn exercise(p: &mut Player) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("film.y4m");
    let mut film = b"YUV4MPEG2 W2 H2 F10:1 Cmono\n".to_vec();
    for i in 0..1200 {
        film.extend_from_slice(b"FRAME\n");
        film.extend_from_slice(&[i as u8; 4]);
    }
    std::fs::write(&path, film).unwrap();
    p.list = vec![path];
    p.start(0, false);
    p.wait_ready();
    p.seek(5.);
    let run = |p: &mut Player, until: f64| {
        let start = Instant::now();
        while p.playing && p.pos < until {
            p.go_on(0.02);
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{} {}",
                p.pos,
                p.msg
            );
            std::thread::sleep(Duration::from_millis(1))
        }
    };
    let fail = |p: &mut Player| {
        let m = p.media.as_mut().unwrap();
        m.seek(p.pos);
        // Nothing has arrived since, so the failure is all there is.
        m.end = false;
        (m.shown, m.failure) = (None, Some("Broken".into()));
        m.queue.clear();
        m.samples.clear();
        p.go_on(0.)
    };
    run(p, 5.5);
    fail(p);
    assert!(p.playing && p.msg.contains("damaged part"), "{}", p.msg);
    assert!((6.5..6.7).contains(&p.pos), "{}", p.pos);
    run(p, 8.);
    assert!(p.playing && p.pos >= 8.);
    // Nothing but failures from here on. The steps get longer, then it ends.
    let mut tries = 0;
    while p.playing {
        tries += 1;
        assert!(tries < 10);
        p.wait_ready();
        fail(p)
    }
    assert_eq!(
        (tries, p.msg.as_str(), p.media.is_some()),
        (6, "Broken", false)
    );
    p.list.clear();
    p.start(0, false)
}

/// Plays a file in real time while the program stumbles again and again, as
/// it does on a busy machine. Later the file comes late as well, as from a
/// disk that wakes up or over a network. The time has to go on whatever happens.
#[test]
#[ignore = "a file named by BEAR_PLAY, from tests/stumble.py"]
fn keeps_playing() {
    let file = std::env::var_os("BEAR_PLAY").unwrap();
    let (mut p, _canvas, _ctx, _font) = initialize().unwrap();
    p.list.push(file.into());
    p.start(0, false);
    p.wait_ready();
    let end = p.media.as_ref().unwrap().duration();
    p.repeat = true;
    let start = Instant::now();
    let (mut last, mut moved, mut seed) = (Instant::now(), Instant::now(), 7u32);
    let (mut pos, mut worst) = (0., Duration::ZERO);
    let mut rounds = 0;
    let mut generation = None;
    while start.elapsed() < Duration::from_secs(14) {
        if generation != Some(p.ui.generation)
            && let Some(m) = &mut p.media
        {
            generation = Some(p.ui.generation);
            let (tx, late) = std::sync::mpsc::sync_channel(1);
            let rx = std::mem::replace(&mut m.rx, late);
            std::thread::spawn(move || {
                let mut seed = 1u32;
                for chunk in rx {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    if start.elapsed() > Duration::from_secs(5) && seed >> 24 < 24 {
                        std::thread::sleep(Duration::from_millis(400))
                    }
                    if tx.send(chunk).is_err() {
                        break;
                    }
                }
            });
        }
        let now = Instant::now();
        p.go_on((now - last).as_secs_f64().min(0.1));
        assert!(p.playing, "stopped at {pos}: {}", p.msg);
        last = now;
        if p.pos != pos {
            rounds += u32::from(p.pos < pos);
            pos = p.pos;
            moved = now
        }
        worst = worst.max(moved.elapsed());
        assert!(
            moved.elapsed() < Duration::from_secs(4),
            "stands still at {pos} of {end}, shows {:?}",
            p.media.as_ref().and_then(|m| m.shown)
        );
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let wait = match seed >> 24 {
            0..12 => 90 + (seed >> 8 & 255) as u64,
            12..40 => 40,
            _ => 4,
        };
        std::thread::sleep(Duration::from_millis(wait))
    }
    println!(
        "{rounds} rounds of {end:.2} s, longest pause {worst:?} {}",
        p.msg
    )
}
