// SDL stays on the main thread. One indexer coalesces pending opens and
// one decoder owns the active file, packet index and reference pictures.
use super::*;
use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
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
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn open(&mut self, path: PathBuf, track: usize, restore: bool) {
        self.cancel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        let slide = self.seconds();
        let queue = self.queue.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<Request>();
            std::thread::spawn(move || {
                while let Ok(mut job) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        job = newer
                    }
                    let result = std::panic::catch_unwind(|| {
                        bear_player::open_interruptible(&job.path, job.track, job.cancel)
                    })
                    .map_err(|_| "Indexer failed".to_string())
                    .and_then(|r| r)
                    .and_then(|mut m| {
                        let still = matches!(extension(&job.path).as_str(), "bmp" | "gif" | "png")
                            && m.frames.len() == 1
                            && !m.is_streaming();
                        if still {
                            m.timeline = Default::default();
                            m.fps = 1. / job.slide;
                        }
                        let mut state = Playback::new(m)?;
                        state.still = still;
                        state.replay = crate::dsp::replay_db(&job.path).unwrap_or(0.);
                        static FALLBACK: std::sync::OnceLock<Option<Arc<Font>>> =
                            std::sync::OnceLock::new();
                        if let Some(f) = FALLBACK.get_or_init(|| {
                            for path in std::env::var_os("BEAR_SUBTITLE_FONT")
                                .map(PathBuf::from)
                                .into_iter()
                                .chain([
                                    PathBuf::from("C:/Windows/Fonts/arial.ttf"),
                                    PathBuf::from(
                                        "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
                                    ),
                                ])
                            {
                                if let Ok(raw) = fs::read(path)
                                    && let Ok(font) = Font::from_bytes(raw, Default::default())
                                {
                                    return Some(Arc::new(font));
                                }
                            }
                            None
                        }) {
                            state.fonts.push(f.clone());
                        }
                        let path = job.path.with_extension("chapters");
                        if path.metadata().is_ok_and(|v| v.len() < 1 << 20)
                            && let Ok(s) = fs::read_to_string(path)
                        {
                            state.chapters.extend(bear_player::chapters::sidecar(&s));
                        }
                        state.chapters.retain(|(t, _)| *t < state.duration);
                        state.chapters.sort_by(|a, b| a.0.total_cmp(&b.0));
                        state.chapters.dedup_by(|a, b| a.0 == b.0);
                        Ok(state)
                    });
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
    pub fn poll(&mut self) -> Option<(OpenResult, usize, bool)> {
        let (rx, track, restore) = self.pending.as_ref()?;
        let result = match rx.try_recv() {
            Ok(v) => v,
            Err(TryRecvError::Empty) => return None,
            Err(_) => Err("Indexer disconnected".into()),
        };
        let event = (result, *track, *restore);
        self.cancel();
        Some(event)
    }
}
struct Image {
    index: usize,
    field: Option<usize>,
    pixels: Vec<u8>,
}
struct Chunk {
    recovered: u64,
    image: Option<Image>,
    pcm: Vec<[f32; 2]>,
    elapsed: Duration,
    last: bool,
}
type Output = Result<Chunk, String>;
struct Seek {
    delay: i64,
    time: f64,
    output: SyncSender<Output>,
}
pub struct Playback {
    tx: Sender<Seek>,
    rx: Receiver<Output>,
    queue: VecDeque<Image>,
    capacity: usize,
    origin: usize,
    duration: f64,
    tracks: usize,
    captions: Vec<Vec<Cue>>,
    pub shown: Option<usize>,
    pub dropped: u64,
    pub recovered: u64,
    end: bool,
    failure: Option<String>,
    pub video: bool,
    pub still: bool,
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
    pub samples: Vec<[f32; 2]>,
    pub decode_ms: f64,
    pub stalls: u64,
    pub waiting: bool,
    #[cfg(test)]
    streamed: bool,
}
impl Playback {
    pub fn new(mut media: Media) -> OpenResult {
        media.enable_recovery();
        let size = media.w * media.h * 3;
        let capacity = (48 * 1024 * 1024 / size.max(1)).clamp(1, 6);
        let (tx, commands) = mpsc::channel::<Seek>();
        let mut state = Self {
            tx,
            rx: mpsc::channel().1,
            capacity,
            origin: 0,
            queue: VecDeque::new(),
            duration: media.duration(),
            tracks: media.audio_tracks(),
            captions: media.subtitle_tracks().to_vec(),
            shown: None,
            dropped: 0,
            recovered: 0,
            end: false,
            failure: None,
            video: !media.frames.is_empty(),
            still: false,
            replay: 0.,
            delay: 0,
            audio: !media.samples.is_empty(),
            rate: media.rate,
            w: media.w,
            h: media.h,
            fps: media.fps,
            timeline: media.timeline.clone(),
            chapters: media.chapters().to_vec(),
            languages: media.languages().to_vec(),
            fonts: media
                .take_fonts()
                .into_iter()
                .filter_map(|v| {
                    std::panic::catch_unwind(|| Font::from_bytes(v, Default::default()))
                        .ok()?
                        .ok()
                })
                .map(Arc::new)
                .collect(),
            first_field: None,
            samples: vec![],
            frames: vec![],
            decode_ms: 0.,
            stalls: 0,
            waiting: true,
            #[cfg(test)]
            streamed: media.is_streaming(),
        };
        let (video, audio, duration) = (state.video, state.audio, state.duration);
        std::thread::Builder::new()
            .name("bear-decode".into())
            .stack_size(8 << 20)
            .spawn(move || {
                while let Ok(mut job) = commands.recv() {
                    while let Ok(newer) = commands.try_recv() {
                        job = newer
                    }
                    if let Err(e) = produce(&mut media, &job, video, audio, duration) {
                        let _ = job.output.send(Err(e));
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        state.seek(0.);
        Ok(state)
    }
    pub fn duration(&self) -> f64 {
        self.duration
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
        // Discard the receiver first: this also wakes a producer blocked on
        // a full queue. No old frame can enter the replacement channel.
        let (output, rx) = mpsc::sync_channel(self.capacity);
        self.rx = rx;
        self.origin = (time * self.rate as f64) as usize;
        self.queue.clear();
        self.samples.clear();
        self.frames.clear();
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
        (self.frames.len() + self.queue.len()) * self.w * self.h * 3 + self.samples.len() * 8
    }
    pub fn sample(&self, index: usize) -> Option<[f32; 2]> {
        self.samples.get(index.checked_sub(self.origin)?).copied()
    }
    pub fn poll(&mut self, time: f64) -> Result<bool, String> {
        let played = (time * self.rate as f64) as usize;
        let consumed = played.saturating_sub(self.origin).min(self.samples.len());
        if consumed >= 4096 {
            self.samples.drain(..consumed);
            self.origin += consumed
        }
        let target = self.timeline.frame(time, self.fps);
        while self.failure.is_none()
            && !self.end
            && self.queue.len() < self.capacity
            && self.samples.len() < 32768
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
            self.samples.extend(chunk.pcm);
            self.recovered = chunk.recovered;
            self.decode_ms = chunk.elapsed.as_secs_f64() * 1000.;
            if let Some(image) = chunk.image {
                self.queue.push_back(image)
            }
            self.end = chunk.last;
        }
        while self
            .queue
            .front()
            .is_some_and(|image| image.index <= target)
        {
            let image = self.queue.pop_front().unwrap();
            if let Some(last) = self.shown {
                self.dropped += image.index.saturating_sub(last + 1) as u64;
            }
            self.shown = Some(image.index);
            self.first_field = image.field;
            self.frames = vec![image.pixels];
        }
        let ready = (!self.video || self.shown == Some(target) || self.end && self.shown.is_some())
            && (!self.audio || self.sample(played).is_some() || self.end);
        if !ready && let Some(e) = self.failure.take() {
            return Err(e);
        }
        if !ready && !self.waiting {
            self.stalls += 1
        }
        self.waiting = !ready;
        Ok(ready)
    }
}
fn produce(
    media: &mut Media,
    job: &Seek,
    video: bool,
    audio: bool,
    duration: f64,
) -> Result<(), String> {
    let rate = media.rate as f64;
    let mut position = job.time;
    let mut sample = (position * rate) as usize;
    let mut frame = media.timeline.frame(position, media.fps);
    let mut need_image = video;
    loop {
        let start = Instant::now();
        let image = if need_image {
            media.prepare(frame)?;
            let index = frame.saturating_sub(media.origin()).min(
                media
                    .frames
                    .len()
                    .checked_sub(1)
                    .ok_or("Missing video frame")?,
            );
            Some(Image {
                index: frame,
                field: media.first_field,
                pixels: media.frames[index].clone(),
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
        let mut pcm = vec![];
        if audio {
            let end = ((until * rate).ceil() as usize).min(sample + 4096);
            pcm.reserve(end.saturating_sub(sample));
            while sample < end {
                let source = sample as i64 - job.delay;
                pcm.push(if source < 0 || source as f64 >= duration * rate {
                    [0.; 2]
                } else {
                    media.sample(source as usize)?
                });
                sample += 1;
            }
        }
        let last = until >= duration;
        let chunk = Chunk {
            recovered: media.recovered,
            image,
            pcm,
            elapsed: start.elapsed(),
            last,
        };
        if job.output.send(Ok(chunk)).is_err() || last {
            return Ok(());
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
