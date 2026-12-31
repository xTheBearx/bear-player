//! Load covers, slides and sidecar metadata for playback and previews.

use super::*;
use std::sync::OnceLock;

/// Recognize stills from the decoded image, even without an extension.
pub(super) fn slide_time(m: &mut Media, path: &std::path::Path, seconds: f64) -> bool {
    let legacy = matches!(
        extension(path).as_str(),
        "bmp" | "gif" | "png" | "jpg" | "jpeg"
    );
    let image = m.photo.is_some() || legacy;
    let still = image && m.frames.len() == 1 && !m.is_streaming();
    if still {
        m.timeline = Default::default();
        m.fps = 1. / seconds;
    }
    still
}
pub(super) fn prepare(mut m: Media, job: &Request) -> OpenResult {
    let still = slide_time(&mut m, &job.path, job.slide);
    let mut state = Playback::new(m)?;
    state.source.still = still;
    if state.source.audio && !state.source.video {
        state.output.art = embedded_cover(&job.path).or_else(|| {
            if bear_player::network::remote(&job.path) || crate::antivirus::enabled() {
                return None;
            }
            cover_files(&job.path).find_map(|p| read_cover(bear_player::system::open(&p).ok()?))
        });
    }
    state.replay = crate::dsp::replay_db(&job.path).unwrap_or(0.);
    Ok(extras(state, &job.path))
}
fn fallback() -> Option<Arc<Font>> {
    static FALLBACK: OnceLock<Option<Arc<Font>>> = OnceLock::new();
    FALLBACK
        .get_or_init(|| {
            let specified = std::env::var_os("BEAR_SUBTITLE_FONT");
            let serif = "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf";
            for path in specified.map(PathBuf::from).into_iter().chain([
                PathBuf::from("C:/Windows/Fonts/arial.ttf"),
                PathBuf::from(serif),
            ]) {
                if let Ok(raw) = fs::read(path)
                    && let Some(font) = Font::from_bytes(raw)
                {
                    return Some(Arc::new(font));
                }
            }
            None
        })
        .clone()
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
    extras: Option<Receiver<Extras>>,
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

struct Extras {
    font: Option<Arc<Font>>,
    chapters: Vec<(f64, String)>,
}

fn load_extras(path: &std::path::Path) -> Extras {
    let font = fallback();
    let chapters = bear_player::system::read_text(path, (1 << 20) - 1)
        .map(|s| bear_player::chapters::sidecar(&s))
        .unwrap_or_default();
    Extras { font, chapters }
}

struct Lookup {
    path: PathBuf,
    stop: std::sync::Weak<AtomicBool>,
    result: Sender<Extras>,
}

// A first video frame should not wait for a font read or for a directory
// lookup beside the movie. Bound both the worker count and the backlog.
fn lookups() -> Option<&'static SyncSender<Lookup>> {
    static QUEUE: OnceLock<Option<SyncSender<Lookup>>> = OnceLock::new();
    QUEUE
        .get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<Lookup>(8);
            std::thread::Builder::new()
                .name("bear-chapters".into())
                .spawn(move || {
                    while let Ok(job) = rx.recv() {
                        if let Some(stop) = job.stop.upgrade()
                            && !stop.load(Ordering::Relaxed)
                        {
                            let _ = job.result.send(load_extras(&job.path));
                        }
                    }
                })
                .ok()?;
            Some(tx)
        })
        .as_ref()
}

impl Playback {
    fn add_extras(&mut self, extras: Extras) {
        self.fonts.extend(extras.font);
        self.source.chapters.extend(extras.chapters);
        self.sort_chapters();
    }

    pub(super) fn receive_extras(&mut self) {
        let Some(rx) = self.metadata.extras.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => (),
            Ok(value) => {
                self.add_extras(value);
                self.fresh = true;
            }
        }
        self.metadata.extras = None;
    }
}

pub(super) fn extras(mut state: Playback, source: &std::path::Path) -> Playback {
    let path = source.with_extension("chapters");
    if state.source.video
        && !state.source.still
        && let Some(queue) = lookups()
    {
        let (result, rx) = mpsc::channel();
        let job = Lookup {
            path: path.clone(),
            stop: Arc::downgrade(&state._stop.0),
            result,
        };
        if queue.try_send(job).is_ok() {
            state.metadata.extras = Some(rx);
            state.sort_chapters();
            return state;
        }
    }
    state.add_extras(load_extras(&path));
    state
}

impl Request {
    pub(super) fn preview(path: &std::path::Path) -> Self {
        Self {
            hardware: false,
            page: None,
            region: None,
            slide: 5.,
            cancel: Arc::default(),
            path: path.to_owned(),
            track: 0,
            reply: mpsc::channel().0,
        }
    }
}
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
pub(super) fn read_cover(file: fs::File) -> Option<Art> {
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
pub(super) fn embedded_cover(path: &std::path::Path) -> Option<Art> {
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
pub(super) fn cover_files(path: &std::path::Path) -> impl Iterator<Item = PathBuf> + '_ {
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
fn video_has_a_first_frame_before_late_chapter_delivery() {
    let raw = b"YUV4MPEG2 W2 H2 F25:1 Cmono\nFRAME\n\x10\x10\x10\x10";
    let mut media = Playback::new(Media::decode(raw).unwrap()).unwrap();
    let (tx, rx) = mpsc::channel();
    media.metadata.extras = Some(rx);
    let start = Instant::now();
    while !media.poll(0.).unwrap() {
        media.learn();
        assert!(start.elapsed().as_secs() < 5);
        std::thread::yield_now();
    }
    assert!(media.source.chapters.is_empty());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scene.chapters");
    fs::write(&path, "0 Start\n1 Beyond duration").unwrap();
    tx.send(load_extras(&path)).ok().unwrap();
    media.learn();
    assert_eq!(media.source.chapters, [(0., "Start".to_string())]);
    assert!(media.fresh);
    assert!(media.metadata.extras.is_none());
}
