//! State shared by playback, opening and decode workers.

#[cfg(any(windows, target_os = "linux"))]
use super::slots;
use crate::playback_failure::Failure;
use bear_player::{Card, Facts, Media, Planes, font::Font, surround::Pcm, text::Cue};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Receiver, Sender, SyncSender},
    },
    time::{Duration, Instant},
};

pub(super) type OpenResult = Result<Playback, String>;
pub(super) struct Request {
    /// An explicit foreground grant, never inherited by auxiliary readers.
    pub(super) hardware: bool,
    pub(super) page: Option<usize>,
    pub(super) region: Option<[usize; 4]>,
    pub(super) slide: f64,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) path: PathBuf,
    pub(super) track: usize,
    pub(super) reply: Sender<OpenResult>,
}
/// What a player wants of the graphics card, and what it got.
#[derive(Default)]
pub(super) struct Wish {
    /// One retired picture, never the one being displayed. Parent process only.
    pub(super) spare: Vec<u8>,
    /// The colours that it converts.
    pub(super) card: Card,
    pub(super) decode: bool,
    pub(super) inspect: bool,
    #[cfg(any(windows, target_os = "linux"))]
    pub(super) direct: bool,
    #[cfg(any(windows, target_os = "linux"))]
    pub(super) slots: Option<Arc<slots::Slots>>,
    /// The one that decodes.
    pub(super) device: Option<String>,
}
#[derive(Default)]
pub(super) struct Image {
    #[cfg(any(windows, target_os = "linux"))]
    pub(super) direct: Option<bear_player::DirectFrame>,
    // Released when the image leaves the queue or the seek is cancelled.
    #[cfg(any(windows, target_os = "linux"))]
    pub(super) _slot: Option<slots::Slot>,
    pub(super) info: Option<Arc<bear_player::FrameInfo>>,
    pub(super) index: usize,
    pub(super) field: Option<usize>,
    /// The colours, unless the pixels are RGB.
    pub(super) planes: Option<Planes>,
    pub(super) photo: Option<bear_player::Photo>,
    pub(super) pixels: Vec<u8>,
}
/// What the decoder knows of the file from a chunk on, which may be more than
/// before.
pub(super) struct Known {
    pub(super) timeline: bear_player::Timeline,
    pub(super) fps: f64,
    /// How many places the pictures before have moved on the timeline.
    pub(super) moved: isize,
    pub(super) captions: Option<Vec<Vec<Cue>>>,
}
impl Known {
    pub(super) fn new(media: &mut Media, moved: isize) -> Self {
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
pub(super) struct Span {
    pub(super) duration: f64,
    pub(super) soon: bool,
}
pub(super) struct Chunk {
    pub(super) known: Option<Known>,
    pub(super) recovered: u64,
    pub(super) image: Option<Image>,
    pub(super) pcm: Pcm,
    pub(super) elapsed: Duration,
    pub(super) last: bool,
}
pub(super) type Output = Result<Chunk, Failure>;
pub(super) struct Seek {
    pub(super) delay: i64,
    pub(super) time: f64,
    pub(super) output: SyncSender<Output>,
}
pub(super) struct Stop(pub(super) Arc<AtomicBool>);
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
pub(super) type PlaybackChannel = (Playback, Receiver<Seek>, Arc<AtomicBool>);

pub struct Playback {
    // Rust drops fields in declaration order. Signal the decoder before
    // releasing decoded frames, graphics resources and subtitle tracks.
    pub(super) _stop: Stop,
    /// Stream properties and metadata that may be refined while playing.
    pub source: Description,
    pub output: PlaybackOutput,
    pub stats: PlaybackStats,
    pub(super) tx: Sender<Seek>,
    pub(super) rx: Receiver<Output>,
    pub(super) queue: VecDeque<Image>,
    pub(super) capacity: usize,
    pub(super) origin: usize,
    pub(super) end: bool,
    pub(super) failure: Option<Failure>,
    pub replay: f32,
    pub delay: i32,
    pub timeline: bear_player::Timeline,
    pub fonts: Vec<Arc<Font>>,
    pub(super) wish: Arc<Mutex<Wish>>,
    pub waiting: bool,
    pub(super) metadata: Pending,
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
    pub(super) duration: f64,
    pub(super) tracks: usize,
    pub live: bool,
    pub audio: bool,
    pub video: bool,
    pub still: bool,
    pub(super) photo_depth: Option<u8>,
    pub photo_info: Vec<String>,
    pub pages: (usize, usize),
    pub photo_source: Option<(usize, usize)>,
    pub(super) streamed: bool,
    pub chapters: Vec<(f64, String)>,
    pub languages: Vec<String>,
    pub(super) captions: Vec<Vec<Cue>>,
    /// Stretches of time without data in the file.
    pub missing: Vec<(f64, f64)>,
    pub notice: Option<String>,
    /// Quarter turns to the right that the file asks for.
    pub turns: usize,
    /// Width of a pixel over its height.
    pub pixel: f64,
}
impl Description {
    pub(super) fn new(m: &Media, still: bool) -> Self {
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
pub struct Art {
    pub data: Vec<u8>,
    pub w: usize,
    pub h: usize,
}

/// Track late metadata from the decoder and the independent sidecar reader.
#[derive(Default)]
pub(super) struct Pending {
    pub isolated: bool,
    pub facts: Option<Receiver<Facts>>,
    pub learned: bool,
    pub brought: usize,
    #[cfg(test)]
    pub streamed: bool,
    pub(super) extras: Option<Receiver<Extras>>,
}

impl Pending {
    pub fn new(brought: usize, _streamed: bool) -> Self {
        Self {
            brought,
            #[cfg(test)]
            streamed: _streamed,
            ..Default::default()
        }
    }
}

pub(super) struct Extras {
    pub(super) font: Option<Arc<Font>>,
    pub(super) chapters: Vec<(f64, String)>,
}
