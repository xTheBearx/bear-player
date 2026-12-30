// Carry HEVC depth decisions with one repair, never across recordings.
use super::*;
use crate::demux::raw;
use std::sync::atomic::{AtomicU64, Ordering};

mod evidence;
mod output;
mod quality;

/// How to handle missing HEVC bit depth. This never converts pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RepairDepth {
    /// Use the strongest available evidence.
    #[default]
    Auto,
    /// Reconstruct missing settings as 8-bit HEVC.
    Eight,
    /// Reconstruct missing settings as 10-bit HEVC.
    Ten,
    /// Also save the other interpretation if both remain plausible.
    Both,
}

impl RepairDepth {
    fn requested(self) -> Option<usize> {
        match self {
            Self::Eight => Some(8),
            Self::Ten => Some(10),
            _ => None,
        }
    }
}

/// Files actually saved and the reason for the selected bit depth.
#[derive(Debug)]
pub struct RepairResult {
    pub path: PathBuf,
    pub text: String,
    pub alternate: Option<PathBuf>,
    pub uncertain: bool,
    pub selected: Option<RepairDepth>,
}

/// Controls and progress callback for one repair operation.
pub struct RepairOptions<'a> {
    pub depth: RepairDepth,
    pub cancel: Arc<AtomicBool>,
    pub report: &'a (dyn Fn(String) + Sync),
}

/// As `repair`, with a per-recording choice for inferred HEVC settings.
/// No existing files are replaced. Progress is reported on the calling thread.
pub fn repair_with_depth(
    damaged: &Path,
    healthy: Option<&Path>,
    out: &Path,
    options: RepairOptions<'_>,
) -> Result<RepairResult, String> {
    if out.exists() {
        return Err(format!("{} exists already", out.display()));
    }
    let RepairOptions {
        depth,
        cancel,
        report,
    } = options;
    index::interruptible(cancel, || {
        let mut job = Job {
            path: damaged,
            out,
            input: open(damaged)?,
            map: scan_file(damaged, report).ok_or(STOP)?,
            depth: State::new(depth),
            report,
        };
        let model = healthy.map(|p| learn(&mut open(p)?)).transpose();
        let (path, text) = job.run(healthy, model)?;
        Ok(job.depth.result(path, text))
    })
}

fn scan_file(path: &Path, report: &(dyn Fn(String) + Sync)) -> Option<Map> {
    let last = AtomicU64::new(u64::MAX);
    scan::scan(path, &|done, all| {
        let part = done * 100 / all.max(1);
        if last.swap(part, Ordering::Relaxed) != part {
            report(format!("Searching the file… {part}%"))
        }
    })
}

#[derive(Clone, Default)]
pub(super) struct State {
    mode: RepairDepth,
    detail: String,
    uncertain: bool,
    selected: Option<RepairDepth>,
    pub(super) other: Option<(usize, Vec<u8>)>,
    alternate: Option<PathBuf>,
    terminal: bool,
}

impl State {
    fn new(mode: RepairDepth) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }

    pub(super) fn fresh(&self) -> Self {
        Self::new(self.mode)
    }

    pub(super) fn reset(&mut self) {
        *self = self.fresh();
    }

    pub(super) fn stop(&self) -> bool {
        self.terminal || index::active().is_none()
    }

    pub(super) fn automatic(&self) -> bool {
        self.mode == RepairDepth::Auto
    }

    fn result(self, path: PathBuf, mut text: String) -> RepairResult {
        if !self.detail.is_empty() {
            text.push_str(". ");
            text.push_str(&self.detail);
        }
        if let Some(other) = &self.alternate {
            text.push_str(&format!(". Also saved {}", other.display()));
        }
        RepairResult {
            path,
            text,
            alternate: self.alternate,
            uncertain: self.uncertain,
            selected: self.selected,
        }
    }

    fn reject<T>(&mut self, message: String) -> Result<T, String> {
        self.terminal = true;
        Err(message)
    }

    fn confirm(&mut self, parts: &[Part]) -> Result<(), String> {
        let Some(p) = parts.iter().find(|p| p.track.codec == Codec::Hevc) else {
            self.reset();
            return Ok(());
        };
        let sets = raw::sets(&Codec::Hevc, &p.track.private);
        if let Some(bits) = hevc::depth(&sets) {
            self.confirm_bits(bits)?;
        }
        Ok(())
    }

    pub(super) fn confirm_bits(&mut self, bits: usize) -> Result<(), String> {
        if self.mode.requested().is_some_and(|n| n != bits) {
            return self.reject(format!(
                "The recovered HEVC settings specify {bits} bits. \
                     Use automatic repair to preserve them."
            ));
        }
        self.selected = match bits {
            8 => Some(RepairDepth::Eight),
            10 => Some(RepairDepth::Ten),
            _ => None,
        };
        if self.detail.is_empty() {
            self.detail = format!("Preserved {bits}-bit HEVC settings");
        }
        Ok(())
    }
}

/// A torn hvcC box may still contain all fixed bit-depth fields.
pub(super) fn record(
    input: &mut Input,
    position: u64,
    size: usize,
    codec: &Codec,
) -> Option<Vec<u8>> {
    let data = input.peek(position + 4, size.checked_sub(8)?);
    let partial = *codec == Codec::Hevc && data.len() >= 23;
    (data.len() == size - 8 || partial).then(|| data.to_vec())
}
