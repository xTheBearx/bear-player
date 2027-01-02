//! Send only allow-listed operation and phase names to a bounded local log.
//! File I/O stays off the playback thread. The next event retries a failure.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const LIMIT: u64 = 256 * 1024;
const CURRENT: &str = "events.log";
const PREVIOUS: &str = "previous.log";
const CLOSED: &[u8] = b"clean exit\n";

struct Record {
    operation: &'static str,
    phase: &'static str,
}

fn operation(label: &str) -> &'static str {
    match label {
        "open" => "open",
        "seek" => "seek",
        "focus lost" => "focus lost",
        "focus gained" => "focus gained",
        "menu" => "menu",
        "display reset" => "display reset",
        "restart" => "decoder restart",
        "delay" => "window delayed",
        "sample" => "running",
        _ => failure(label),
    }
}

fn failure(label: &str) -> &'static str {
    match label {
        "Timeout" => "error timeout",
        "File access" => "error file access",
        "Unsupported format" => "error unsupported format",
        "Network" => "error network",
        "Size limit" => "error size limit",
        "Decoder" => "error decoder",
        _ => "activity",
    }
}

fn phase(label: &str) -> &'static str {
    match label {
        "starting" => "starting",
        "background tasks" => "background tasks",
        "drawing" => "drawing",
        "events" | "waiting for events" | "event delivery" => "events",
        "window move" => "window move",
        "playback" => "playback",
        _ => "other",
    }
}

#[derive(Default)]
pub(in crate::desktop) struct Log {
    sender: Option<SyncSender<Record>>,
    failed: Arc<AtomicBool>,
    done: Option<Receiver<()>>,
}

impl Log {
    pub fn start(&mut self, base: Option<PathBuf>) {
        let Some(base) = base else { return };
        let (tx, rx) = mpsc::sync_channel(64);
        let (finished, done) = mpsc::channel();
        let failed = self.failed.clone();
        let task = std::thread::Builder::new()
            .name("diagnostics".into())
            .spawn(move || {
                run(&base.join("diagnostics"), rx, &failed);
                let _ = finished.send(());
            });
        if task.is_err() {
            self.failed.store(true, Ordering::Relaxed);
            return;
        }
        self.sender = Some(tx);
        self.done = Some(done);
    }

    pub fn record(&self, label: &str, stage: &str) {
        if matches!(label, "click" | "key") {
            // Avoid logging the length or cadence of typed text.
            return;
        }
        if let Some(sender) = &self.sender {
            let record = Record {
                operation: operation(label),
                phase: phase(stage),
            };
            if sender.try_send(record).is_err() {
                self.failed.store(true, Ordering::Relaxed);
            }
        }
    }

    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        let Some(sender) = self.sender.take() else {
            return;
        };
        if !std::thread::panicking() {
            let _ = sender.try_send(Record {
                operation: "clean exit",
                phase: "closing",
            });
        }
        drop(sender);
        if let Some(done) = self.done.take() {
            let _ = done.recv_timeout(Duration::from_millis(200));
        }
    }
}

fn run(dir: &Path, rx: Receiver<Record>, failed: &AtomicBool) {
    let start = if unfinished(dir).unwrap_or(false) {
        "start after incomplete shutdown"
    } else {
        "start"
    };
    let begin = Record {
        operation: start,
        phase: "starting",
    };
    for record in std::iter::once(begin).chain(rx) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let seconds = now.unwrap_or_default().as_secs();
        let Record { operation, phase } = record;
        let line = format!("{seconds}  {phase}  {operation}\n");
        let problem = append(dir, line.as_bytes()).is_err();
        failed.store(problem, Ordering::Relaxed);
    }
}

fn unfinished(dir: &Path) -> io::Result<bool> {
    if !dir.symlink_metadata()?.is_dir() {
        return Ok(false);
    }
    let path = dir.join(CURRENT);
    regular(&path)?;
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    if len < CLOSED.len() as u64 {
        return Ok(len > 0);
    }
    file.seek(SeekFrom::End(-(CLOSED.len() as i64)))?;
    let mut tail = [0; CLOSED.len()];
    file.read_exact(&mut tail)?;
    Ok(tail != CLOSED)
}

fn regular(path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(_) => Err(io::Error::other("Expected a regular log file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn locked(path: &Path) -> io::Result<File> {
    regular(path)?;
    let mut options = OpenOptions::new();
    // Windows requires read or write access for an exclusive lock.
    options.read(true).append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    for _ in 0..5 {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(io::ErrorKind::WouldBlock.into())
}

fn append(dir: &Path, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    if !dir.symlink_metadata()?.is_dir() || bytes.len() as u64 > LIMIT {
        return Err(io::Error::other("Invalid log destination"));
    }
    let path = dir.join(CURRENT);
    let mut file = locked(&path)?;
    let size = file.metadata()?.len();
    if size > LIMIT {
        return Err(io::Error::other("Existing log exceeds size limit"));
    }
    if size + bytes.len() as u64 > LIMIT {
        let previous = dir.join(PREVIOUS);
        regular(&previous)?;
        fs::rename(&path, previous)?;
        file.unlock()?;
        drop(file);
        file = locked(&path)?;
    }
    file.write_all(bytes)?;
    // A concurrent process launch may briefly inherit this descriptor.
    file.unlock()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_keeps_two_files_and_never_crosses_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        for byte in b"abc" {
            let block = vec![*byte; LIMIT as usize];
            append(dir.path(), &block).unwrap();
        }
        assert_eq!(dir.path().read_dir().unwrap().count(), 2);
        let read = |name| fs::read(dir.path().join(name)).unwrap();
        assert_eq!(read(CURRENT), vec![b'c'; LIMIT as usize]);
        assert_eq!(read(PREVIOUS), vec![b'b'; LIMIT as usize]);
    }

    #[test]
    fn both_sides_of_an_event_wait_use_the_public_event_category() {
        assert_eq!(phase("waiting for events"), "events");
        assert_eq!(phase("event delivery"), "events");
    }

    #[test]
    fn incomplete_shutdown_keeps_last_phase_and_redacts_untrusted_input() {
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("diagnostics");
        append(&dir, b"0  drawing  open\n").unwrap();
        let mut log = Log::default();
        log.start(Some(base.path().to_owned()));
        let secret = "https://user:password@example.org/private/movie.mkv";
        log.record(secret, secret);
        log.record("File access", "playback");
        log.record("delay", "window move");
        drop(log);
        let text = fs::read_to_string(dir.join(CURRENT)).unwrap();
        assert!(text.contains("drawing  open"));
        assert!(text.contains("start after incomplete shutdown"));
        assert!(text.contains("playback  error file access"));
        assert!(text.contains("window move  window delayed"));
        assert!(!unfinished(&dir).unwrap());
        for part in ["user", "password", "example.org", "private", "movie"] {
            assert!(!text.contains(part));
        }
    }

    #[test]
    fn private_mode_disables_output_and_folder_errors_can_recover() {
        let mut log = Log::default();
        log.start(None);
        log.record("open", "events");
        assert!(log.sender.is_none());
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("diagnostics");
        fs::write(&dir, b"occupied").unwrap();
        log.start(Some(base.path().to_owned()));
        wait_for(|| log.failed());
        fs::remove_file(&dir).unwrap();
        log.record("seek", "playback");
        wait_for(|| !log.failed());
        drop(log);
        let text = fs::read_to_string(dir.join(CURRENT)).unwrap();
        assert!(text.contains("playback  seek"));
    }

    #[cfg(unix)]
    #[test]
    fn links_cannot_redirect_the_log() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("other");
        fs::write(&outside, b"unchanged").unwrap();
        symlink(&outside, dir.path().join(CURRENT)).unwrap();
        assert!(append(dir.path(), b"open").is_err());
        assert_eq!(fs::read(outside).unwrap(), b"unchanged");
    }

    fn wait_for(test: impl Fn() -> bool) {
        for _ in 0..200 {
            if test() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("log worker did not update its status");
    }
}
