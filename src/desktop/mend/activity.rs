// Retain per-file repair reports in the session without changing playback.
use super::*;
use std::collections::HashSet;

pub(in crate::desktop) struct Plan {
    pub(in crate::desktop) id: u64,
    pub(in crate::desktop) files: Vec<PathBuf>,
    pub(in crate::desktop) skipped: usize,
}

impl Plan {
    pub(super) fn new(id: u64, list: &[PathBuf]) -> Self {
        let mut seen = HashSet::new();
        let local = |p: &&PathBuf| !bear_player::network::remote(p);
        let paths = list.iter().filter(local).filter(|p| seen.insert(*p));
        let files = paths.cloned().collect::<Vec<_>>();
        Self {
            id,
            skipped: list.len() - files.len(),
            files,
        }
    }
}

pub(in crate::desktop) struct Record {
    pub(in crate::desktop) title: String,
    pub(in crate::desktop) report: String,
    saved: bool,
}

#[derive(Default)]
pub(in crate::desktop) struct Activity {
    pub(in crate::desktop) id: u64,
    pub(in crate::desktop) files: Vec<PathBuf>,
    pub(in crate::desktop) finished: Vec<Record>,
    pub(in crate::desktop) stopped: bool,
    batch: bool,
}

fn confidence(done: &RepairResult) -> String {
    let bits = match done.selected {
        Some(Eight | RepairDepth::ForceEight) => 8,
        Some(Ten | RepairDepth::ForceTen) => 10,
        Some(RepairDepth::Twelve) => 12,
        _ => return String::new(),
    };
    format!("{} · {bits}-bit · ", done.confidence.label())
}

pub(super) fn message(done: &RepairResult) -> String {
    format!("{}{}", confidence(done), done.text)
}

impl Activity {
    pub(super) fn new(id: u64, files: Vec<PathBuf>, batch: bool) -> Self {
        Self {
            id,
            files,
            batch,
            ..Self::default()
        }
    }

    pub(super) fn next(&self) -> Option<PathBuf> {
        if self.stopped {
            return None;
        }
        self.files.get(self.finished.len()).cloned()
    }

    pub(super) fn saved(&mut self, done: &RepairResult) {
        let label = confidence(done);
        self.finished.push(Record {
            title: format!("{label}Saved"),
            report: done.report(),
            saved: true,
        });
    }

    pub(super) fn failed(&mut self, reason: String) {
        let title = if self.stopped { "Cancelled" } else { "Failed" };
        self.finished.push(Record {
            title: title.into(),
            report: reason,
            saved: false,
        });
    }

    pub(super) fn progress(&self, text: &str) -> String {
        if !self.batch {
            return text.to_string();
        }
        let total = self.files.len();
        let current = self.finished.len() + 1;
        format!("{current} of {total} · {text}")
    }

    pub(super) fn summary(&self) -> String {
        let saved = self.finished.iter().filter(|r| r.saved).count();
        let count = self.files.len();
        if self.stopped {
            let skipped = count.saturating_sub(self.finished.len());
            format!("Stopped · {saved} of {count} repaired · {skipped} skipped")
        } else {
            format!("Finished · {saved} of {count} repaired")
        }
    }
}
