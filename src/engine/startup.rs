//! Coalesce foreground opens and prepare adjacent stills off the SDL thread.

use super::{
    isolated,
    metadata::prepare,
    slides::{self, SLIDE_SECONDS},
    state::{OpenResult, Playback, Request, Stop},
};
use bear_player::{Details, Media};
#[cfg(test)]
use std::fs;
use std::path::Path;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    time::{Duration, Instant},
};

type Report = Mutex<Option<Arc<Details>>>;

type Seed = Option<Box<Ready>>;

struct Open {
    job: Request,
    ready: Seed,
}

#[derive(Clone, Copy, Default)]
struct Selection {
    hardware: bool,
    track: usize,
    restore: bool,
    page: Option<usize>,
    region: Option<[usize; 4]>,
}

#[derive(Default)]
pub struct Loader {
    pub interval: usize,
    cancel: Option<Stop>,
    queue: Option<Sender<Open>>,
    pending: Option<(Receiver<OpenResult>, Selection)>,
    details: Option<Arc<Details>>,
    report: Arc<Report>,
}

impl Loader {
    pub fn interval_label(&self) -> String {
        slides::label(self.interval)
    }

    pub(super) fn seconds(&self) -> f64 {
        slides::seconds(self.interval)
    }

    /// A still always uses the same decoded frame. Update only its clock,
    /// including when the setting changed while the file was opening.
    pub fn time_slide(&self, m: &mut Playback) {
        if m.source.still {
            m.source.duration = SLIDE_SECONDS[self.interval] as f64;
            m.source.fps = self.seconds().recip();
        }
    }

    pub fn cancel(&mut self) {
        self.cancel = None;
        self.pending = None;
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
        let selection = Selection {
            track,
            restore,
            ..Default::default()
        };
        self.start(path, selection, None);
    }

    pub fn trusted(&mut self, path: PathBuf, track: usize, restore: bool) {
        let selection = Selection {
            hardware: true,
            track,
            restore,
            ..Default::default()
        };
        self.start(path, selection, None);
    }

    pub fn open_region(&mut self, path: PathBuf, region: [usize; 4]) {
        let selection = Selection {
            region: Some(region),
            ..Default::default()
        };
        self.start(path, selection, None);
    }

    pub fn open_page(&mut self, path: PathBuf, page: usize) {
        let selection = Selection {
            page: Some(page),
            ..Default::default()
        };
        self.start(path, selection, None);
    }

    fn start(&mut self, path: PathBuf, selection: Selection, ready: Seed) {
        self.cancel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(Stop(cancel.clone()));
        let (reply, rx) = mpsc::channel();
        let job = Request {
            hardware: selection.hardware,
            slide: self.seconds(),
            cancel,
            path,
            page: selection.page,
            region: selection.region,
            track: selection.track,
            reply,
        };
        let queue = self.queue.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let report = self.report.clone();
            std::thread::spawn(move || index(rx, report));
            tx
        });
        let _ = queue.send(Open { job, ready });
        self.pending = Some((rx, selection));
    }

    pub fn reopen_pending(&mut self, path: &Path, hardware: bool) {
        if let Some((_, selection)) = &self.pending {
            let mut retry = *selection;
            let photo = retry.page.is_some() || retry.region.is_some();
            retry.hardware = hardware && !photo;
            self.start(path.to_owned(), retry, None);
        }
    }

    pub fn poll(&mut self) -> Option<(OpenResult, usize, bool)> {
        let (rx, selection) = self.pending.as_ref()?;
        let result = match rx.try_recv() {
            Ok(v) => v,
            Err(TryRecvError::Empty) => return None,
            Err(_) => Err("Indexer disconnected".into()),
        };
        let event = (result, selection.track, selection.restore);
        self.details = self.report.lock().ok().and_then(|mut v| v.take());
        self.cancel();
        Some(event)
    }
}

fn index(rx: Receiver<Open>, report: Arc<Report>) {
    while let Ok(mut open) = rx.recv() {
        while let Ok(newer) = rx.try_recv() {
            open = newer;
        }
        let Open { job, ready } = open;
        if job.cancel.load(Ordering::Relaxed) {
            continue;
        }
        // A failed open must not show details from a cancelled job.
        *report.lock().unwrap() = None;
        let result = std::panic::catch_unwind(|| {
            if let Some(still) = ready.filter(|r| r.current(&job.path)) {
                *report.lock().unwrap() = still.details;
                return Ok(still.media);
            }
            decode(&job, &report)
        })
        .unwrap_or_else(|_| Err("Indexer failed".into()));
        if job.reply.send(result).is_ok() {
            crate::wake::notify();
        }
    }
}

fn decode(job: &Request, report: &Report) -> OpenResult {
    let local = isolated::local_file(&job.path);
    let hardware = job.hardware && local;
    if isolated::required(hardware) {
        return isolated::load(job, report, true);
    }
    let mut opened = if let Some(region) = job.region {
        Media::playback_region(&job.path, region)
    } else if let Some(page) = job.page {
        Media::playback_page(&job.path, page)
    } else {
        let cancel = job.cancel.clone();
        bear_player::open_interruptible(&job.path, job.track, cancel)
    };
    if !job.cancel.load(Ordering::Relaxed) {
        let facts = bear_player::details(&job.path, opened.as_mut().ok());
        *report.lock().unwrap() = Some(Arc::new(facts))
    }
    prepare(opened?, job)
}

// The file identity is checked on the indexer, never on the UI thread.
#[derive(PartialEq, Eq)]
struct Stamp {
    length: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

fn stamp(path: &Path) -> Option<Stamp> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    let m = path.symlink_metadata().ok()?;
    if !m.is_file() || m.len() > 12 << 20 {
        return None;
    }
    Some(Stamp {
        length: m.len(),
        modified: m.modified().ok()?,
        #[cfg(unix)]
        identity: (m.dev(), m.ino(), m.ctime(), m.ctime_nsec()),
    })
}

struct Ready {
    path: PathBuf,
    stamp: Stamp,
    media: Playback,
    details: Option<Arc<Details>>,
}

impl Ready {
    fn current(&self, path: &Path) -> bool {
        !crate::antivirus::enabled()
            && self.path == path
            && stamp(path).as_ref() == Some(&self.stamp)
    }
}

// Serial speculative opens, at most two retained frames. Idle previews
// release their decoder, file and IPC queues as soon as the frame arrives.
struct Batch {
    paths: [Option<PathBuf>; 2],
    cancel: Arc<AtomicBool>,
    ready: Sender<Box<Ready>>,
}

#[derive(Default)]
pub(crate) struct Ahead {
    queue: Option<Sender<Batch>>,
    active: Option<(Stop, Receiver<Box<Ready>>)>,
}

impl Ahead {
    pub(crate) fn cancel(&mut self) {
        self.active = None;
    }

    pub(crate) fn warm(&mut self, paths: [Option<PathBuf>; 2]) {
        self.cancel();
        let queue = self.queue.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || prefetch(rx));
            tx
        });
        let (ready, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.active = Some((Stop(cancel.clone()), rx));
        let _ = queue.send(Batch {
            paths,
            ready,
            cancel,
        });
    }

    pub fn open(&mut self, loader: &mut Loader, path: PathBuf, restore: bool) {
        let ready = self
            .active
            .take()
            .and_then(|(_, rx)| rx.try_iter().find(|item| item.path == path));
        let selection = Selection {
            restore,
            ..Default::default()
        };
        loader.start(path, selection, ready);
    }
}

fn prefetch(rx: Receiver<Batch>) {
    while let Ok(mut batch) = rx.recv() {
        while let Ok(newer) = rx.try_recv() {
            batch = newer;
        }
        for path in batch.paths.into_iter().flatten() {
            if batch.cancel.load(Ordering::Relaxed) {
                break;
            }
            let cancel = batch.cancel.clone();
            let result = std::panic::catch_unwind(|| read_still(path, cancel));
            if let Ok(Some(ready)) = result {
                let _ = batch.ready.send(Box::new(ready));
            }
        }
    }
}

fn read_still(path: PathBuf, cancel: Arc<AtomicBool>) -> Option<Ready> {
    if crate::antivirus::enabled() || bear_player::network::remote(&path) {
        return None;
    }
    let before = stamp(&path)?;
    let job = Request {
        hardware: false,
        slide: 1.,
        cancel,
        page: None,
        region: None,
        path,
        track: 0,
        reply: mpsc::channel().0,
    };
    let report = Mutex::default();
    let mut media = decode(&job, &report).ok()?;
    if !media.source.still || media.source.audio || media.source.live {
        return None;
    }
    finish_still(&mut media, &job.cancel)?;
    let ready = Ready {
        path: job.path,
        stamp: before,
        media,
        details: report.into_inner().ok()?,
    };
    ready.current(&ready.path).then_some(ready)
}

fn finish_still(media: &mut Playback, cancel: &AtomicBool) -> Option<()> {
    const LIMIT: usize = 32 << 20;
    if media.source.w.saturating_mul(media.source.h) > LIMIT / 3 {
        return None;
    }
    let start = Instant::now();
    while !media.poll(0.).ok()? {
        if cancel.load(Ordering::Relaxed) || start.elapsed().as_secs() >= 10 {
            return None;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    if media.bytes() > LIMIT || media.output.frames.len() != 1 {
        return None;
    }
    media._stop.0.store(true, Ordering::Relaxed);
    media.tx = mpsc::channel().0;
    media.rx = mpsc::channel().1;
    media.end = true;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, n: usize) {
        let file = fs::File::create(path).unwrap();
        bear_player::png::encode(file, n, 1, &vec![35; 3 * n]).unwrap();
    }

    fn opened(loader: &mut Loader) -> Playback {
        let start = Instant::now();
        loop {
            if let Some((Ok(media), track, restore)) = loader.poll() {
                assert_eq!(track, 0);
                assert!(restore);
                return media;
            }
            assert!(loader.busy() && start.elapsed().as_secs() < 10);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn prepared_stills_release_the_decoder_and_obey_the_current_timer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        write(&path, 2);
        let mut ahead = Ahead::default();
        ahead.warm([Some(path.clone()), None]);
        let (_, rx) = ahead.active.as_ref().unwrap();
        let ready = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(ready.media._stop.0.load(Ordering::Relaxed));
        assert!(ready.current(&path));
        let mut loader = Loader::default();
        let selection = Selection {
            restore: true,
            ..Default::default()
        };
        loader.start(path, selection, Some(ready));
        let mut m = opened(&mut loader);
        assert_eq!(m.output.frames[0], [35; 6]);
        assert!(m.poll(0.).unwrap());
        assert!(loader.details().is_some());
        loader.time_slide(&mut m);
        assert_eq!(m.duration(), 0.);
        loader.interval = 4;
        loader.time_slide(&mut m);
        assert_eq!(m.duration(), 5.);
    }

    #[test]
    fn stale_thumbnail_is_reopened_under_current_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        write(&path, 1);
        let ready = read_still(path.clone(), Arc::default()).unwrap();
        write(&path, 2);
        assert!(!ready.current(&path));
        let mut ahead = Ahead::default();
        let (tx, rx) = mpsc::channel();
        tx.send(Box::new(ready)).unwrap();
        ahead.active = Some((Stop(Arc::default()), rx));
        let mut loader = Loader::default();
        ahead.open(&mut loader, path, true);
        assert!(ahead.active.is_none());
        assert_eq!(opened(&mut loader).source.w, 2);
    }

    #[test]
    fn superseded_batch_and_loader_drop_signal_cancellation() {
        let mut ahead = Ahead::default();
        ahead.warm([None, None]);
        let (stop, _) = ahead.active.as_ref().unwrap();
        let flag = stop.0.clone();
        ahead.warm([None, None]);
        assert!(flag.load(Ordering::Relaxed));
        let mut loader = Loader::default();
        loader.open_page("none.tiff".into(), 2);
        loader.reopen_pending(Path::new("none.tiff"), true);
        assert!(!loader.pending.as_ref().unwrap().1.hardware);
        assert_eq!(loader.pending.as_ref().unwrap().1.page, Some(2));
        let flag = loader.cancel.as_ref().unwrap().0.clone();
        drop(loader);
        assert!(flag.load(Ordering::Relaxed));
    }

    #[test]
    fn oversized_input_is_not_speculatively_opened() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large.png");
        let file = fs::File::create(&path).unwrap();
        file.set_len((12 << 20) + 1).unwrap();
        assert!(stamp(&path).is_none());
        assert!(stamp(dir.path()).is_none());
    }
}
