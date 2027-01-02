// Repair of a damaged movie, on a thread of its own.
use super::*;
use RepairDepth::{Auto, Eight, Ten};
use bear_player::{RepairDepth, RepairOptions, RepairResult, repair_with_depth};
use bear_player::{RepairPreview, preview_repair};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};

mod activity;
mod coordinator;
#[cfg(test)]
mod tests;
use activity::{Activity, Plan};
#[cfg(test)]
pub(super) use tests::run as exercise;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Prompt {
    Choose(u64),
    Offer,
    Advanced(u64),
    Preview(u64),
    Activity(usize),
    Report(u64, usize),
    Batch(u64),
}

#[derive(Clone, Copy)]
pub(super) enum Choice {
    Start(RepairDepth, u64),
    Also(u64),
    Preview(u64),
    Compare(u64),
    PlanBatch,
    BeginBatch(u64),
    Cancel(u64),
}

impl Choice {
    fn target(menu: Option<Menu>, depth: RepairDepth, id: u64) -> bool {
        match menu {
            Some(Menu::Files) => depth == Auto,
            Some(Menu::Hevc(Prompt::Choose(generation))) => generation == id,
            Some(Menu::Hevc(Prompt::Preview(_))) => true,
            _ => false,
        }
    }

    /// A stale button cannot confirm an override or a queued batch.
    pub(super) fn shown(self, menu: Option<Menu>) -> bool {
        use RepairDepth::{ForceEight, ForceTen};
        match self {
            Self::Start(ForceEight | ForceTen, id) => {
                menu == Some(Menu::Hevc(Prompt::Advanced(id)))
            }
            Self::BeginBatch(id) => menu == Some(Menu::Hevc(Prompt::Batch(id))),
            Self::Compare(_) => menu == Some(Menu::Hevc(Prompt::Offer)),
            Self::Preview(id) => menu == Some(Menu::Hevc(Prompt::Choose(id))),
            Self::Start(d, id) => Self::target(menu, d, id),
            Self::PlanBatch => menu == Some(Menu::Files),
            Self::Also(_) => {
                let current = Some(Menu::Hevc(Prompt::Offer));
                let show = matches!(menu, Some(Menu::Hevc(Prompt::Preview(_))));
                menu == current || show
            }
            Self::Cancel(_) => {
                matches!(menu, Some(Menu::Hevc(Prompt::Activity(_))))
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Mend {
    job: Option<Job>,
    pub(super) offer: Option<Offer>,
    pub(super) ready: Option<Ready>,
    pub(super) activity: Activity,
    pub(super) plan: Option<Plan>,
    pub(super) status: String,
    pub(super) serial: u64,
}

pub(super) struct Ready {
    pub(super) id: u64,
    pub(super) generation: u64,
    pub(super) comparison: bool,
    pub(super) image: RepairPreview,
}

impl Mend {
    pub(super) fn comparing(&self) -> bool {
        let mode = self.job.as_ref().map(|j| &j.mode);
        matches!(mode, Some(Mode::Preview(..)))
    }

    pub(super) fn current(&self) -> Option<&Path> {
        self.job.as_ref().map(|j| j.damaged.as_path())
    }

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
    Preview(u64, bool),
    Batch,
}

impl Mode {
    fn inputs(&self) -> (Option<&Path>, RepairDepth) {
        match self {
            Self::Normal(d) | Self::Additional(d, _) => (None, *d),
            Self::Healthy(p) => (Some(p), Auto),
            Self::Batch | Self::Preview(..) => (None, Auto),
        }
    }

    fn run(
        &self,
        from: &Path,
        cancel: Arc<AtomicBool>,
        report: &(dyn Fn(String) + Sync),
    ) -> Result<Outcome, String> {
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
        if matches!(self, Self::Preview(..)) {
            return preview_repair(from, options).map(Outcome::Preview);
        }
        let name = output(from, label, &options.cancel);
        let out = name.ok_or("Repair cancelled")?;
        let result = repair_with_depth(from, good, &out, options);
        result.map(|r| Outcome::Saved(Box::new(r)))
    }

    fn other(&self, done: &RepairResult) -> Option<RepairDepth> {
        let eligible = done.uncertain && done.can_compare;
        if !matches!(self, Self::Normal(Auto)) || !eligible {
            return None;
        }
        match (done.selected, &done.alternate) {
            (Some(Eight), None) => Some(Ten),
            (Some(Ten), None) => Some(Eight),
            _ => None,
        }
    }
}

enum Outcome {
    Saved(Box<RepairResult>),
    Preview(RepairPreview),
}

type Answer = Result<Outcome, String>;

struct Job {
    result: Receiver<Answer>,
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

fn publish_progress(shown: &Mutex<Option<String>>, text: String) {
    if shown.lock().unwrap().replace(text).is_none() {
        crate::wake::notify();
    }
}

impl Job {
    fn start(path: PathBuf, mode: Mode) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let (from, flag) = (path.clone(), cancel.clone());
        let progress = Arc::new(Mutex::new(None));
        let shown = progress.clone();
        let task = mode.clone();
        let working = engine::Working::new();
        let result = job::spawn("media repair", move || {
            let _working = working;
            let report = |text| publish_progress(&shown, text);
            let run = || task.run(&from, flag, &report);
            let answer = catch_unwind(AssertUnwindSafe(run));
            answer.unwrap_or_else(|_| Err("The repair failed".into()))
        })
        .unwrap_or_else(|_| {
            // Deliver spawn failures through the same path as interrupted jobs.
            crate::wake::notify();
            mpsc::channel().1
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
fn output(path: &Path, label: &str, cancel: &AtomicBool) -> Option<PathBuf> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let end = path.extension().unwrap_or_default().to_string_lossy();
    (1..)
        .take_while(|_| !cancel.load(Ordering::Relaxed))
        .map(|i| match i {
            1 => format!("{stem} ({label}).{end}"),
            _ => format!("{stem} ({label} {i}).{end}"),
        })
        .map(|name| path.with_file_name(name))
        .find(|p| {
            let kinds = ["mp4", "mkv", "aac", "mp3", "ac3"];
            !p.exists() && kinds.iter().all(|e| !p.with_extension(e).exists())
        })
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
    pub(super) fn repair(&mut self, file: Option<PathBuf>, model: PathBuf) {
        self.mend_file(file, Mode::Healthy(model))
    }

    fn show_repair(&mut self, job: &Job, done: RepairResult) {
        let message = activity::message(&done);
        if let Mode::Additional(_, primary) = &job.mode {
            if self.list.contains(primary) {
                self.list.push(done.path);
                self.reset_order()
            }
            self.msg = message;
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
            format!("{message} · Both copies added to the queue")
        } else {
            message
        }
    }

    fn offer_depth(&mut self, job: &Job, other: RepairDepth) {
        let progress = Some(Menu::Hevc(Prompt::Activity(0)));
        let blocked = self.ui.menu.is_some() && self.ui.menu != progress;
        if blocked || self.ui.asking.is_some() {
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
    let cancel = AtomicBool::new(true);
    assert!(output(&path, "repaired", &cancel).is_none());
    cancel.store(false, Ordering::Relaxed);
    let output = |p: &Path, s: &str| output(p, s, &cancel).unwrap();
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
        ..RepairResult::default()
    };
    assert_eq!(mode.other(&result), None);
    result.uncertain = true;
    assert_eq!(mode.other(&result), None);
    result.can_compare = true;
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
