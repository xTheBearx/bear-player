// Repair of a movie with a lost index, on a thread of its own.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};
#[derive(Default)]
pub(super) struct Mend(Option<Job>);
struct Job {
    result: Receiver<Result<String, String>>,
    damaged: PathBuf,
    output: PathBuf,
    cancel: Arc<AtomicBool>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed)
    }
}
/// A free name beside the damaged file.
fn output(path: &std::path::Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let end = path.extension().unwrap_or_default().to_string_lossy();
    (1..)
        .map(|i| match i {
            1 => format!("{stem} (repaired).{end}"),
            _ => format!("{stem} (repaired {i}).{end}"),
        })
        .map(|name| path.with_file_name(name))
        .find(|p| !p.exists())
        .unwrap()
}
impl Player {
    pub(super) fn mend(&mut self, healthy: PathBuf) {
        let Some(damaged) = self.list.get(self.idx).cloned() else {
            return;
        };
        if self.ui.mend.0.is_some() {
            self.msg = "A repair is already running".into();
            return;
        }
        if damaged == healthy {
            self.msg = "Choose another file from the same camera or program".into();
            return;
        }
        let output = output(&damaged);
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, result) = mpsc::channel();
        let (from, to, flag) = (damaged.clone(), output.clone(), cancel.clone());
        let working = engine::Working::new();
        std::thread::spawn(move || {
            let _working = working;
            let run = || bear_player::repair(&from, &healthy, &to, flag);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
            let _ = tx.send(result.unwrap_or_else(|_| Err("The repair failed".into())));
        });
        self.ui.mend.0 = Some(Job {
            result,
            damaged,
            output,
            cancel,
        });
        self.msg = "Repairing…".into()
    }
    /// Put the repaired file in the place of the damaged one.
    pub(super) fn update_mend(&mut self) {
        let Some(job) = &self.ui.mend.0 else { return };
        let result = match job.result.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The repair failed".into()),
        };
        let job = self.ui.mend.0.take().unwrap();
        match result {
            Ok(text) => {
                match self.list.iter().position(|p| *p == job.damaged) {
                    Some(i) => {
                        self.list[i] = job.output.clone();
                        if i == self.idx {
                            self.load(i)
                        }
                    }
                    None => self.list.push(job.output.clone()),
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
}
