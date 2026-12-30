// Repair of a damaged movie, on a thread of its own.
use super::*;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};
#[derive(Default)]
pub(super) struct Mend(Option<Job>);
impl Mend {
    pub(super) fn busy(&self) -> bool {
        self.0.is_some()
    }
}
struct Job {
    result: Receiver<Result<(PathBuf, String), String>>,
    damaged: PathBuf,
    /// What is being done, until it was shown.
    progress: Arc<Mutex<Option<String>>>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed)
    }
}
/// A free name beside the damaged file. The repair may choose another ending.
fn output(path: &std::path::Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let end = path.extension().unwrap_or_default().to_string_lossy();
    (1..)
        .map(|i| match i {
            1 => format!("{stem} (repaired).{end}"),
            _ => format!("{stem} (repaired {i}).{end}"),
        })
        .map(|name| path.with_file_name(name))
        .find(|p| {
            let others = ["mp4", "mkv", "aac", "mp3", "ac3"].map(|e| p.with_extension(e));
            !p.exists() && others.iter().all(|p| !p.exists())
        })
        .unwrap()
}
impl Player {
    /// Repair the current file, after the pattern of a healthy one if given.
    pub(super) fn mend(&mut self, healthy: Option<PathBuf>) {
        self.mend_file(self.list.get(self.idx).cloned(), healthy)
    }
    pub(super) fn mend_file(&mut self, damaged: Option<PathBuf>, healthy: Option<PathBuf>) {
        let Some(damaged) = damaged else {
            self.msg = "Open the damaged file first".into();
            return;
        };
        if self.ui.mend.0.is_some() {
            self.msg = "A repair is already running".into();
            return;
        }
        if healthy.as_ref() == Some(&damaged) {
            self.msg = "Choose another file from the same camera or program".into();
            return;
        }
        let output = output(&damaged);
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, result) = mpsc::channel();
        let (from, flag) = (damaged.clone(), cancel.clone());
        let progress = Arc::new(Mutex::new(None));
        let shown = progress.clone();
        let working = engine::Working::new();
        std::thread::spawn(move || {
            let _working = working;
            let report = |text| *shown.lock().unwrap() = Some(text);
            let run = || bear_player::repair(&from, healthy.as_deref(), &output, flag, &report);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
            let _ = tx.send(result.unwrap_or_else(|_| Err("The repair failed".into())));
        });
        self.ui.mend.0 = Some(Job {
            result,
            damaged,
            progress,
            cancel,
        });
        self.msg = "Repairing…".into()
    }
    /// Put the repaired file in the place of the damaged one.
    pub(super) fn update_mend(&mut self) {
        let Some(job) = &self.ui.mend.0 else { return };
        let result = match job.result.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => {
                if let Some(text) = job.progress.lock().unwrap().take() {
                    self.msg = text
                }
                return;
            }
            Err(TryRecvError::Disconnected) => Err("The repair failed".into()),
        };
        let job = self.ui.mend.0.take().unwrap();
        match result {
            Ok((output, text)) => {
                match self.list.iter().position(|p| *p == job.damaged) {
                    Some(i) => {
                        self.list[i] = output;
                        if i == self.idx {
                            self.load(i)
                        }
                    }
                    None => self.list.push(output),
                }
                self.msg = text
            }
            Err(e) => self.msg = e,
        }
    }
}
#[test]
fn free_names() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.b.mp4");
    let first = output(&path);
    assert!(first.ends_with("a.b (repaired).mp4"));
    std::fs::write(first, b"").unwrap();
    assert!(output(&path).ends_with("a.b (repaired 2).mp4"));
    std::fs::write(folder.path().join("a.b (repaired 2).mkv"), b"").unwrap();
    assert!(output(&path).ends_with("a.b (repaired 3).mp4"));
}
