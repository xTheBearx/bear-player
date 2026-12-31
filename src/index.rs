// A cache miss always falls back to probing. Never cache decoded samples,
// paths or codec state. An application must opt in by choosing a directory.
use std::{
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
};
static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();
/// Set the process-wide seek index directory once. Returns the supplied path
/// unchanged if another call has already chosen a directory.
pub fn set_index_directory(path: PathBuf) -> Result<(), PathBuf> {
    DIRECTORY.set(path)
}
const MAX: usize = 16 << 20;
pub(crate) struct Cache(PathBuf);
fn checksum(b: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    b.hash(&mut h);
    h.finish()
}
impl Cache {
    pub fn for_file(path: &Path) -> Option<Self> {
        let dir = DIRECTORY.get()?;
        Self::at(dir, path)
    }
    fn at(dir: &Path, path: &Path) -> Option<Self> {
        let mut h = DefaultHasher::new();
        let mut f = File::open(path).ok()?;
        let meta = f.metadata().ok()?;
        fs::canonicalize(path).ok()?.hash(&mut h);
        meta.modified().ok()?.hash(&mut h);
        meta.len().hash(&mut h);
        let mut bytes = vec![0; meta.len().min(4096) as usize];
        for p in [0, meta.len().saturating_sub(bytes.len() as u64)] {
            f.seek(SeekFrom::Start(p)).ok()?;
            f.read_exact(&mut bytes).ok()?;
            bytes.hash(&mut h);
        }
        Some(Self(dir.join(format!("v1-{:016x}.idx", h.finish()))))
    }
    pub fn read(&self) -> Option<Vec<u64>> {
        let mut data = vec![];
        File::open(&self.0)
            .ok()?
            .take(MAX as u64 + 1)
            .read_to_end(&mut data)
            .ok()?;
        if data.len() > MAX || data.len() % 8 != 0 || data.len() < 16 {
            return None;
        }
        let (sum, body) = data.split_at(8);
        if checksum(body).to_le_bytes() != sum {
            return None;
        }
        Some(
            body.as_chunks::<8>()
                .0
                .iter()
                .map(|n| u64::from_le_bytes(*n))
                .collect(),
        )
    }
    pub fn write(&self, values: impl Iterator<Item = u64>) {
        let mut data = vec![];
        for v in values {
            if data.len() + 16 > MAX {
                return;
            }
            data.extend_from_slice(&v.to_le_bytes());
        }
        if let Some(parent) = self.0.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let tmp = self.0.with_extension(format!("{}.tmp", std::process::id()));
        if let Ok(mut f) = File::create_new(&tmp) {
            let ok = f
                .write_all(&checksum(&data).to_le_bytes())
                .and_then(|_| f.write_all(&data));
            drop(f);
            if ok.is_err() || fs::rename(&tmp, &self.0).is_err() {
                let _ = fs::remove_file(tmp);
            }
        }
    }
}
#[test]
fn changed_or_corrupt_index_is_not_reused() {
    let folder = std::env::temp_dir().join(format!(
        "bear-index-{}-{:?}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&folder).unwrap();
    let path = folder.join("test");
    fs::write(&path, b"content").unwrap();
    let cache = Cache::at(&folder, &path).unwrap();
    cache.write([1, 2, 1 << 40].into_iter());
    assert_eq!(cache.read().unwrap(), [1, 2, 1 << 40]);
    fs::write(&cache.0, [0; 32]).unwrap();
    assert!(cache.read().is_none());
    fs::write(&path, b"changed").unwrap();
    assert_ne!(Cache::at(&folder, &path).unwrap().0, cache.0);
    fs::remove_dir_all(folder).unwrap();
}

// Cancellation only applies during the current open, including deep scans
// performed by individual demuxers. Concurrent opens have independent flags.
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
thread_local! {
 static CANCEL:std::cell::RefCell<Option<Arc<AtomicBool>>>=const{std::cell::RefCell::new(None)};
}
pub(crate) fn active() -> Option<()> {
    CANCEL.with_borrow(|flag| {
        (!flag.as_ref().is_some_and(|v| v.load(Ordering::Relaxed))).then_some(())
    })
}
/// Open a playback source with a zero-based audio track and a shared
/// cancellation flag. Setting the flag requests cancellation at the next
/// checkpoint. Open, decoding and cancellation failures return a message.
pub fn open_interruptible(
    path: &Path,
    track: usize,
    cancel: Arc<AtomicBool>,
) -> Result<crate::Media, String> {
    interruptible(cancel, || {
        if !crate::network::remote(path) {
            // A title of a disc seems to lie in the file of its tables.
            let table = path.parent().filter(|p| p.is_file());
            crate::system::open(table.unwrap_or(path)).map_err(|e| e.to_string())?;
        }
        crate::Media::playback_soon(path, track)
    })
}
pub(crate) fn interruptible<T>(
    cancel: Arc<AtomicBool>,
    run: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    struct Restore(Option<Arc<AtomicBool>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CANCEL.set(self.0.take());
        }
    }
    let _guard = Restore(CANCEL.replace(Some(cancel)));
    active().ok_or("Open cancelled")?;
    let result = run();
    active().ok_or("Open cancelled")?;
    result
}
/// Work on `n` jobs with a few threads that are cancelled together. Every
/// thread has a state of its own. Nothing if cancelled.
pub(crate) fn share<S, T: Send>(
    n: usize,
    threads: usize,
    begin: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, usize) -> T + Sync,
) -> Option<Vec<T>> {
    let done = race(n, threads, begin, |s, i| {
        Err::<std::convert::Infallible, _>(work(s, i))
    });
    active()?;
    Some(done.err()?.into_iter().flatten().collect())
}
fn run_workers(threads: usize, run: impl Fn() + Sync) {
    let flag = CANCEL.with_borrow(|f| f.clone());

    if threads < 2 {
        run()
    } else {
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    CANCEL.set(flag.clone());
                    run()
                });
            }
        })
    }
}
fn publish_first<T>(
    best: &std::sync::atomic::AtomicUsize,
    found: &std::sync::Mutex<Option<(usize, T)>>,
    i: usize,
    v: T,
) {
    best.fetch_min(i, Ordering::Relaxed);
    let mut found = found.lock().unwrap();
    if found.as_ref().is_none_or(|f| f.0 > i) {
        *found = Some((i, v))
    }
}
/// The first of `n` jobs in their order that succeeds, or what the failed
/// ones left. Later jobs may have begun in the meantime.
pub(crate) fn race<S, T: Send, E: Send>(
    n: usize,
    threads: usize,
    begin: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, usize) -> Result<T, E> + Sync,
) -> Result<(usize, T), Vec<Option<E>>> {
    use std::sync::{Mutex, atomic::AtomicUsize};
    let next = AtomicUsize::new(0);
    let best = AtomicUsize::new(usize::MAX);
    let found: Mutex<Option<(usize, T)>> = Mutex::new(None);
    let failed: Mutex<Vec<Option<E>>> = Mutex::new((0..n).map(|_| None).collect());
    let run = || {
        let mut state = begin();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= n || i > best.load(Ordering::Relaxed) || active().is_none() {
                break;
            }
            match work(&mut state, i) {
                Ok(v) => publish_first(&best, &found, i, v),
                Err(e) => failed.lock().unwrap()[i] = Some(e),
            }
        }
    };
    run_workers(threads.min(n), run);
    let success = found.into_inner().unwrap();
    success.ok_or_else(|| failed.into_inner().unwrap())
}
/// Threads for work in the background.
pub(crate) fn threads() -> usize {
    static LIMIT: OnceLock<usize> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        let set = std::env::var("BEAR_THREADS")
            .ok()
            .and_then(|v| v.parse().ok());
        let free = || std::thread::available_parallelism().map_or(2, |n| n.get());
        set.unwrap_or_else(free).clamp(1, 16)
    })
}
#[test]
fn first_success_wins() {
    let r = race(
        100,
        4,
        || (),
        |_, i| if i % 7 == 6 { Ok(i) } else { Err(i) },
    );
    assert_eq!(r, Ok((6, 6)));
    let r = race(3, 4, || (), |_, i| Err::<(), _>(i));
    assert_eq!(r, Err(vec![Some(0), Some(1), Some(2)]));
    assert_eq!(share(5, 2, || 1, |s, i| *s + i), Some(vec![1, 2, 3, 4, 5]));
}
#[test]
fn cancellation_is_scoped() {
    let err = open_interruptible(Path::new("missing"), 0, Arc::new(AtomicBool::new(true)))
        .err()
        .unwrap();
    assert_eq!(err, "Open cancelled");
    assert!(active().is_some());
}
