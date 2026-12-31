// Carry HEVC depth decisions with one repair, never across recordings.
use super::*;
use crate::demux::raw;
use std::sync::atomic::{AtomicU64, Ordering};

mod evidence;
mod output;
mod preview;
mod quality;
mod report;
pub(super) mod verify;
pub use preview::{RepairPreview, preview_repair};
pub use report::RepairConfidence;
pub use verify::RepairStats;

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
    /// Ignore detached metadata and reconstruct as 8-bit after confirmation.
    ForceEight,
    /// Ignore detached metadata and reconstruct as 10-bit after confirmation.
    ForceTen,
    /// Preserve a known 12-bit stream. Never infer 12-bit from a tie.
    Twelve,
}

impl RepairDepth {
    pub(super) fn forced(self) -> bool {
        matches!(self, Self::ForceEight | Self::ForceTen)
    }

    fn requested(self) -> Option<usize> {
        match self {
            Self::Eight | Self::ForceEight => Some(8),
            Self::Ten | Self::ForceTen => Some(10),
            Self::Twelve => Some(12),
            _ => None,
        }
    }
}

/// Files actually saved and the reason for the selected bit depth.
#[derive(Debug, Default)]
pub struct RepairResult {
    /// Path of the primary output saved by the repair.
    pub path: PathBuf,
    /// Human-readable result, which may include output paths.
    pub text: String,
    /// Second saved copy when an alternative interpretation was requested and
    /// successfully written.
    pub alternate: Option<PathBuf>,
    /// Whether evidence left the chosen depth uncertain.
    pub uncertain: bool,
    /// HEVC depth selected for the primary copy when applicable.
    pub selected: Option<RepairDepth>,
    /// Basis for the selected HEVC depth.
    pub confidence: RepairConfidence,
    /// Whether both interpretations can be compared.
    pub can_compare: bool,
    /// Verification results when the output was reopened for checking.
    pub stats: Option<RepairStats>,
    /// Number of source bytes reported as discarded during recovery.
    pub discarded_bytes: u64,
    /// Human-readable evidence used to choose a bit depth.
    pub evidence: String,
}

/// Controls and progress callback for one repair operation.
pub struct RepairOptions<'a> {
    /// Requested HEVC depth policy for this recording.
    pub depth: RepairDepth,
    /// Set this shared flag to request cancellation at a repair checkpoint.
    pub cancel: Arc<AtomicBool>,
    /// Borrowed callback receiving progress messages on the calling thread.
    pub report: &'a (dyn Fn(String) + Sync),
}

/// As [repair], returning all repair evidence and verification results.
/// No existing files are replaced. Progress is reported on the calling thread.
pub fn repair_with_depth(
    damaged: &Path,
    healthy: Option<&Path>,
    out: &Path,
    options: RepairOptions<'_>,
) -> Result<RepairResult, String> {
    check_output(out)?;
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

fn check_output(out: &Path) -> Result<(), String> {
    let dir = out.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(folder) = dir.filter(|p| !p.is_dir()) {
        return Err(format!("Output folder unavailable · {}", folder.display()));
    }
    if out.exists() {
        return Err(format!("{} exists already", out.display()));
    }
    Ok(())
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
    pub(super) mode: RepairDepth,
    pub(super) stats: Option<RepairStats>,
    pub(super) discarded_bytes: u64,
    pub(super) origin: String,
    proven: bool,
    manual: bool,
    comparable: bool,
    detail: String,
    uncertain: bool,
    selected: Option<RepairDepth>,
    pub(super) other: Option<(usize, Vec<u8>)>,
    alternate: Option<PathBuf>,
    pub(super) terminal: bool,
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
        let evidence = [self.origin.as_str(), &self.detail];
        let evidence = evidence.into_iter().filter(|t| !t.is_empty());
        let evidence = evidence.collect::<Vec<_>>().join(" · ");
        RepairResult {
            confidence: self.confidence(),
            can_compare: self.comparable,
            stats: self.stats,
            discarded_bytes: self.discarded_bytes,
            evidence,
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
            12 => Some(RepairDepth::Twelve),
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
