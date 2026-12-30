// Repair of a damaged movie, on a thread of its own.
use super::*;
use RepairDepth::{Auto, Eight, Ten};
use bear_player::{RepairDepth, RepairOptions, RepairResult, repair_with_depth};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Prompt {
    Choose(u64),
    Offer,
}

#[derive(Clone, Copy)]
pub(super) enum Choice {
    Start(RepairDepth, u64),
    Also(u64),
}

#[derive(Default)]
pub(super) struct Mend {
    job: Option<Job>,
    pub(super) offer: Option<Offer>,
}

impl Mend {
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }
}

/// Keep both paths so that a later answer targets the original recording,
/// even when playback has moved to another item.
pub(super) struct Offer {
    pub(super) original: PathBuf,
    pub(super) primary: PathBuf,
    pub(super) other: RepairDepth,
    pub(super) id: u64,
}

#[derive(Clone)]
enum Mode {
    Normal(RepairDepth),
    Healthy(PathBuf),
    Additional(RepairDepth, PathBuf),
}

impl Mode {
    fn inputs(&self) -> (Option<&Path>, RepairDepth) {
        match self {
            Self::Normal(d) | Self::Additional(d, _) => (None, *d),
            Self::Healthy(p) => (Some(p), Auto),
        }
    }

    fn run(
        &self,
        from: &Path,
        cancel: Arc<AtomicBool>,
        report: &(dyn Fn(String) + Sync),
    ) -> Result<RepairResult, String> {
        let (good, depth) = self.inputs();
        let label = match self {
            Self::Additional(Eight, _) => "repaired 8-bit",
            Self::Additional(Ten, _) => "repaired 10-bit",
            _ => "repaired",
        };
        let options = RepairOptions {
            depth,
            cancel,
            report,
        };
        repair_with_depth(from, good, &output(from, label), options)
    }

    fn other(&self, done: &RepairResult) -> Option<RepairDepth> {
        if !matches!(self, Self::Normal(Auto)) || !done.uncertain {
            return None;
        }
        match (done.selected, &done.alternate) {
            (Some(Eight), None) => Some(Ten),
            (Some(Ten), None) => Some(Eight),
            _ => None,
        }
    }
}

struct Job {
    result: Receiver<Result<RepairResult, String>>,
    damaged: PathBuf,
    mode: Mode,
    /// What is being done, until it was shown.
    progress: Arc<Mutex<Option<String>>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed)
    }
}

impl Job {
    fn start(path: PathBuf, mode: Mode) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, result) = mpsc::channel();
        let (from, flag) = (path.clone(), cancel.clone());
        let progress = Arc::new(Mutex::new(None));
        let shown = progress.clone();
        let task = mode.clone();
        let working = engine::Working::new();
        std::thread::spawn(move || {
            let _working = working;
            let report = |text| *shown.lock().unwrap() = Some(text);
            let run = || task.run(&from, flag, &report);
            let answer = catch_unwind(AssertUnwindSafe(run));
            let failed = |_| Err("The repair failed".into());
            let _ = tx.send(answer.unwrap_or_else(failed));
        });
        Self {
            result,
            damaged: path,
            mode,
            progress,
            cancel,
        }
    }
}

/// A free name beside the damaged file. The repair may choose another ending.
fn output(path: &Path, label: &str) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let end = path.extension().unwrap_or_default().to_string_lossy();
    (1..)
        .map(|i| match i {
            1 => format!("{stem} ({label}).{end}"),
            _ => format!("{stem} ({label} {i}).{end}"),
        })
        .map(|name| path.with_file_name(name))
        .find(|p| {
            let kinds = ["mp4", "mkv", "aac", "mp3", "ac3"];
            !p.exists() && kinds.iter().all(|e| !p.with_extension(e).exists())
        })
        .unwrap()
}

/// Replace the original queue entry. Append the alternate at the end so
/// it cannot change the index of a different file now playing.
fn enqueue(
    list: &mut Vec<PathBuf>,
    current: usize,
    damaged: &Path,
    copies: (PathBuf, Option<PathBuf>),
) -> Option<usize> {
    let (primary, alternate) = copies;
    let slot = list
        .get(current)
        .filter(|p| *p == damaged)
        .map(|_| current)
        .or_else(|| list.iter().position(|p| p == damaged));
    match slot {
        Some(i) => list[i] = primary,
        None => list.push(primary),
    }
    list.extend(alternate);
    slot
}

impl Player {
    /// A manual choice belongs to the file the menu was opened for.
    pub(super) fn mend(&mut self, choice: Choice) {
        match choice {
            Choice::Start(depth, id) if id == self.ui.generation => {
                let path = self.list.get(self.idx).cloned();
                self.mend_file(path, Mode::Normal(depth))
            }
            Choice::Start(..) => self.msg = "Reopen the repair menu".into(),
            Choice::Also(id) => {
                let Some(offer) = self.ui.mend.offer.take() else {
                    return;
                };
                if offer.id != id || !self.list.contains(&offer.primary) {
                    self.msg = "Reopen the original to repair it again.".into();
                    return;
                }
                let mode = Mode::Additional(offer.other, offer.primary);
                self.mend_file(Some(offer.original), mode)
            }
        }
    }

    pub(super) fn repair(&mut self, file: Option<PathBuf>, model: PathBuf) {
        self.mend_file(file, Mode::Healthy(model))
    }

    fn mend_file(&mut self, file: Option<PathBuf>, mode: Mode) {
        let Some(damaged) = file else {
            self.msg = "Open the damaged file first".into();
            return;
        };
        if self.ui.mend.busy() {
            self.msg = "A repair is already running".into();
            return;
        }
        if mode.inputs().0 == Some(damaged.as_path()) {
            self.msg = "Choose another file from the same camera or app".into();
            return;
        }
        self.ui.mend.offer = None;
        self.ui.mend.job = Some(Job::start(damaged, mode));
        self.msg = "Repairing…".into()
    }

    pub(super) fn update_mend(&mut self) {
        if self.ui.menu != Some(Menu::Hevc(Prompt::Offer)) {
            self.ui.mend.offer = None;
        }
        let Some(job) = &self.ui.mend.job else { return };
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
        let job = self.ui.mend.job.take().unwrap();
        match result {
            Ok(done) => self.show_repair(&job, done),
            Err(e) => self.msg = e,
        }
    }

    fn show_repair(&mut self, job: &Job, done: RepairResult) {
        if let Mode::Additional(_, primary) = &job.mode {
            if self.list.contains(primary) {
                self.list.push(done.path);
                self.reset_order()
            }
            self.msg = done.text;
            return;
        }
        let ask = job.mode.other(&done);
        let both = done.alternate.is_some();
        let list = &mut self.list;
        let copies = (done.path, done.alternate);
        let slot = enqueue(list, self.idx, &job.damaged, copies);
        if slot.is_none() || both {
            self.reset_order()
        }
        if slot == Some(self.idx) {
            self.load(self.idx);
            if let Some(depth) = ask {
                self.offer_depth(job, depth)
            }
        }
        self.msg = if both {
            format!("Both bit depths added to the queue · {}", done.text)
        } else {
            done.text
        }
    }

    fn offer_depth(&mut self, job: &Job, other: RepairDepth) {
        if self.ui.menu.is_some() || self.ui.asking.is_some() {
            return;
        }
        self.ui.mend.offer = Some(Offer {
            original: job.damaged.clone(),
            primary: self.list[self.idx].clone(),
            other,
            id: self.ui.generation,
        });
        self.ui.menu = Some(Menu::Hevc(Prompt::Offer));
        self.ui.page = 0;
        self.ui.focus = None;
    }
}

#[test]
fn free_names() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.b.mp4");
    let first = output(&path, "repaired");
    assert!(first.ends_with("a.b (repaired).mp4"));
    std::fs::write(first, b"").unwrap();
    assert!(output(&path, "repaired").ends_with("a.b (repaired 2).mp4"));
    std::fs::write(folder.path().join("a.b (repaired 2).mkv"), b"").unwrap();
    assert!(output(&path, "repaired").ends_with("a.b (repaired 3).mp4"));
    let extra = output(&path, "repaired 10-bit");
    assert!(extra.ends_with("a.b (repaired 10-bit).mp4"));
}

#[test]
fn bit_depth_alternate_does_not_reorder_playback() {
    let original = PathBuf::from("cut.mp4");
    let next = PathBuf::from("next.mp4");
    let first = PathBuf::from("first.mp4");
    let other = PathBuf::from("second.mp4");
    let mut list = vec![original.clone(), next.clone()];
    let choices = Some(other.clone());
    let slot = enqueue(&mut list, 1, &original, (first.clone(), choices));
    assert_eq!(slot, Some(0));
    assert_eq!(list, [first, next, other]);
}

#[test]
fn late_repair_never_replaces_the_new_track() {
    let removed = PathBuf::from("removed.mp4");
    let current = PathBuf::from("playing.mp4");
    let saved = PathBuf::from("saved.mp4");
    let mut list = vec![current.clone()];
    assert_eq!(enqueue(&mut list, 0, &removed, (saved.clone(), None)), None);
    assert_eq!(list, [current, saved]);
}

#[test]
fn dropping_a_repair_job_signals_cancellation() {
    let job = Job {
        result: mpsc::channel().1,
        damaged: PathBuf::from("cut.mp4"),
        mode: Mode::Normal(Auto),
        progress: Arc::default(),
        cancel: Arc::default(),
    };
    let cancel = job.cancel.clone();
    drop(job);
    assert!(cancel.load(Ordering::Relaxed));
}

#[test]
fn only_an_uncertain_automatic_repair_offers_a_second_copy() {
    let mode = Mode::Normal(Auto);
    let mut result = RepairResult {
        path: "copy.mp4".into(),
        text: String::new(),
        alternate: None,
        uncertain: false,
        selected: Some(Eight),
    };
    assert_eq!(mode.other(&result), None);
    result.uncertain = true;
    assert_eq!(mode.other(&result), Some(Ten));
    result.selected = Some(Ten);
    assert_eq!(mode.other(&result), Some(Eight));
    let healthy = Mode::Healthy("model.mp4".into());
    assert_eq!(healthy.inputs().1, Auto);
    assert_eq!(healthy.other(&result), None);
    assert_eq!(Mode::Normal(Ten).other(&result), None);
    let second = Mode::Additional(Eight, result.path.clone());
    assert_eq!(second.inputs(), (None, Eight));
    assert_eq!(second.other(&result), None);
    result.alternate = Some("second.mp4".into());
    assert_eq!(mode.other(&result), None);
}

#[test]
fn repair_replaces_the_playing_duplicate() {
    let original = PathBuf::from("cut.mp4");
    let fixed = PathBuf::from("saved.mp4");
    let mut list = vec![original.clone(), original.clone()];
    let slot = enqueue(&mut list, 1, &original, (fixed.clone(), None));
    assert_eq!(slot, Some(1));
    assert_eq!(list, [original, fixed]);
}
