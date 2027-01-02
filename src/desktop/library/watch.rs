//! Watch the current directory off the event thread and deliver ordered snapshots.

use super::files;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::time::Duration;

#[cfg(target_os = "linux")]
#[allow(unsafe_code, reason = "inotify, pipe2 and poll are C functions")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "the change notifications of Windows are C functions"
)]
mod windows;
#[cfg(windows)]
use windows as os;

const SETTLE: Duration = Duration::from_millis(100);
const RETRY: Duration = Duration::from_secs(5);

type Snapshot = Result<Vec<PathBuf>, String>;

pub(super) struct Monitor {
    pub changes: Receiver<Snapshot>,
    // Dropping the receiver releases a blocked sender. Dropping the other
    // two fields interrupts either the retry delay or the native wait.
    _stop: Sender<()>,
    _cancel: Option<os::Cancel>,
}

impl Monitor {
    pub fn start(path: PathBuf) -> std::io::Result<Self> {
        let (events, changes) = mpsc::sync_channel(1);
        let (stop, end) = mpsc::channel();
        let (cancel, signal) = os::pair().unzip();
        std::thread::Builder::new()
            .name("folder monitor".into())
            .spawn(move || run(&path, events, end, signal))?;
        Ok(Self {
            changes,
            _stop: stop,
            _cancel: cancel,
        })
    }
}

enum Notice {
    Changed,
    Stop,
    Unavailable,
}

fn run(root: &Path, events: SyncSender<Snapshot>, end: Receiver<()>, signal: Option<os::Signal>) {
    while end.try_recv() == Err(mpsc::TryRecvError::Empty) {
        // Arm before enumerating, including on the initial pass. Changes
        // during enumeration then trigger another full snapshot. The next
        // scan also covers bursts, queue overflow and renames between watches.
        let listener = signal.as_ref().and_then(|s| os::arm(root).map(|w| (w, s)));
        if events.send(files::folder(root)).is_err() {
            return;
        }
        crate::wake::notify();
        let notice = listener.map_or(Notice::Unavailable, |(w, s)| w.wait(s));
        let delay = match notice {
            Notice::Stop => return,
            Notice::Changed => SETTLE,
            // Unsupported devices and missing directories retry on this
            // worker. A successful retry restores the blocking native wait.
            Notice::Unavailable => RETRY,
        };
        if end.recv_timeout(delay) != Err(RecvTimeoutError::Timeout) {
            return;
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod os {
    use super::*;
    pub struct Cancel;
    pub struct Signal;
    pub struct Listener;
    pub fn pair() -> Option<(Cancel, Signal)> {
        None
    }
    pub fn arm(_: &Path) -> Option<Listener> {
        None
    }
    impl Listener {
        pub fn wait(self, _: &Signal) -> Notice {
            Notice::Unavailable
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn stop(monitor: Monitor) {
        let Monitor {
            changes,
            _stop: stop,
            _cancel: cancel,
        } = monitor;
        drop((stop, cancel));
        assert_eq!(
            changes.recv_timeout(Duration::from_secs(2)),
            Err(RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn initial_scan_and_rename_keep_direct_children_in_order() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("queue");
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::write(root.join("nested/skip.wav"), []).unwrap();
        let last = root.join("z.wav");
        fs::write(&last, []).unwrap();
        let incoming = temp.path().join("staged");
        fs::write(&incoming, []).unwrap();
        // Native delivery must beat the retry interval. Restricted hosts
        // can lack either the cancellation primitive or native file watches.
        let timeout = if os::pair().is_some() && os::arm(&root).is_some() {
            Duration::from_secs(3)
        } else {
            RETRY * 2
        };
        let monitor = Monitor::start(root.clone()).unwrap();
        let snapshot = || monitor.changes.recv_timeout(timeout).unwrap().unwrap();
        assert_eq!(snapshot(), std::slice::from_ref(&last));
        let first = root.join("A.wav");
        fs::rename(incoming, &first).unwrap();
        assert_eq!(snapshot(), [first, last]);
        stop(monitor);
    }

    #[test]
    fn cancellation_interrupts_missing_folder_retry() {
        let temp = tempfile::tempdir().unwrap();
        let monitor = Monitor::start(temp.path().join("absent")).unwrap();
        assert!(monitor.changes.recv_timeout(RETRY).unwrap().is_err());
        stop(monitor);
    }
}
