// SDL stays on the main thread. One indexer coalesces pending opens and
// one decoder owns the active file, packet index and reference pictures.
use super::*;
use bear_player::{Card, Details, Planes};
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
                    let result = std::panic::catch_unwind(|| {
                        let cancel = job.cancel.clone();
                        let mut opened =
                            bear_player::open_interruptible(&job.path, job.track, cancel);
                        if !job.cancel.load(Ordering::Relaxed) {
                            let facts = bear_player::details(&job.path, opened.as_mut().ok());
                            *report.lock().unwrap() = Some(Arc::new(facts))
                        }
                        opened
                    })
                    .map_err(|_| "Indexer failed".to_string())
                    .and_then(|r| r)
                    .and_then(|mut m| {
                        let still = matches!(
                            extension(&job.path).as_str(),
                            "bmp" | "gif" | "png" | "jpg" | "jpeg"
                        ) && m.frames.len() == 1
                            && !m.is_streaming();
                        if still {
                            m.timeline = Default::default();
                            m.fps = 1. / job.slide;
                        }
                        let mut state = Playback::new(m)?;
                        state.still = still;
                        if state.audio && !state.video {
                            state.art =
                                std::panic::catch_unwind(|| cover(&job.path)).ok().flatten();
                        }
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
    pub samples: Vec<[f32; 2]>,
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
    #[cfg(test)]
    streamed: bool,
}
impl Playback {
    pub fn new(mut media: Media) -> OpenResult {
        media.enable_recovery();
        let size = media.w * media.h * 3;
        let capacity = (48 * 1024 * 1024 / size.max(1)).clamp(1, 6);
        let (tx, commands) = mpsc::channel::<Seek>();
        let stop = Arc::new(AtomicBool::new(false));
        let mut state = Self {
            _stop: Stop(stop.clone()),
            tx,
            rx: mpsc::channel().1,
            capacity,
            origin: 0,
            queue: VecDeque::new(),
            live: media.is_radio() || media.is_hls_live(),
            duration: if media.is_radio() || media.is_hls_live() {
                u32::MAX as f64
            } else {
                media.duration()
            },
            tracks: media.audio_tracks(),
            captions: media.subtitle_tracks().to_vec(),
            shown: None,
            info: None,
            dropped: 0,
            recovered: 0,
            end: false,
            failure: None,
            video: !media.frames.is_empty(),
            still: false,
            art: None,
            replay: 0.,
            delay: 0,
            audio: !media.samples.is_empty() || media.has_rtp_audio(),
            rate: media.rate,
            w: media.w,
            h: media.h,
            fps: media.fps,
            timeline: if media.is_hls_live() {
                Default::default()
            } else {
                media.timeline.clone()
            },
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
            planes: None,
            wish: Arc::default(),
            missing: media.missing().to_vec(),
            notice: media.notice().map(String::from),
            turns: media.turns(),
            pixel: media.pixel(),
            decode_ms: 0.,
            stalls: 0,
            waiting: true,
            #[cfg(test)]
            streamed: media.is_streaming(),
        };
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
                while let Ok(mut job) = commands.recv() {
                    while let Ok(newer) = commands.try_recv() {
                        job = newer
                    }
                    let has = (video, audio);
                    if let Err(e) = produce(&mut media, &job, has, duration, &stop, &wish) {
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
        pixels + self.samples.len() * 8
    }
    pub fn sample(&self, index: usize) -> Option<[f32; 2]> {
        self.samples.get(index.checked_sub(self.origin)?).copied()
    }
    /// Pictures may come with the colours they were stored in, for this card
    /// to convert. One that is there already is converted if it is not able.
    pub fn keep_planes(&mut self, card: Card) {
        self.wish.lock().unwrap().card = card;
        let able = |p: &mut Planes| match card {
            Card::Nothing => false,
            Card::Fixed => p.basic().is_some(),
            Card::Any => true,
        };
        if let Some(planes) = self.planes.take_if(|p| !able(p))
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
    (video, audio): (bool, bool),
    duration: f64,
    stop: &Arc<AtomicBool>,
    wish: &Mutex<Wish>,
) -> Result<(), String> {
    if media.is_radio() && video {
        for index in 0.. {
            let start = Instant::now();
            media.keep_planes(wish.lock().unwrap().card);
            let image = media.next_rtp_frame()?.map(|pixels| Image {
                index,
                info: media.info.clone(),
                field: media.first_field,
                planes: Planes::read(&pixels, media.w, media.h),
                pixels,
            });
            let last = image.is_none();
            let pcm = if audio && !last {
                let boundary =
                    |i: usize| (i as f64 * media.rate as f64 / media.fps).round() as usize;
                let n = boundary(index + 1) - boundary(index);
                if n > media.rate as usize * 2 {
                    return Err("Invalid RTP video interval".into());
                }
                media.rtp_audio(n)?
            } else {
                vec![]
            };
            if job
                .output
                .send(Ok(Chunk {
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
            duration
        };
        if live {
            media.timeline = Default::default();
        }
        let rate = media.rate as f64;
        let mut position = job.time;
        let mut sample = (position * rate) as usize;
        let mut frame = media.timeline.frame(position, media.fps);
        let mut need_image = video;
        loop {
            let start = Instant::now();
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
                    planes: Planes::read(&media.frames[index], media.w, media.h),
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
                last: last && !live,
            };
            if job.output.send(Ok(chunk)).is_err() {
                return Ok(());
            }
            if last {
                if !live {
                    return Ok(());
                }
                base += media.segment_frames();
                if let Some(next) = pending
                    .unwrap()
                    .join()
                    .map_err(|_| "Segment worker failed")??
                {
                    *media = next;
                    break;
                }
                let _ = job.output.send(Ok(Chunk {
                    recovered: 0,
                    image: None,
                    pcm: vec![],
                    elapsed: Duration::ZERO,
                    last: true,
                }));
                return Ok(());
            }
            position = until;
            need_image = video && position >= next_frame;
            if need_image {
                frame += 1
            }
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
fn cover(path: &std::path::Path) -> Option<Art> {
    use std::io::Read;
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
    let mut f = fs::File::open(path).ok()?;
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
    for name in [
        "cover.jpg",
        "cover.png",
        "folder.jpg",
        "folder.png",
        "cover.bmp",
        "Folder.jpg",
    ] {
        let file = path.with_file_name(name);
        if file.metadata().is_ok_and(|m| m.len() <= 8 << 20)
            && let Ok(bytes) = fs::read(file)
            && let Some(art) = image(&bytes)
        {
            return Some(art);
        }
    }
    None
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
