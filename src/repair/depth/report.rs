// Describe evidence separately from whether a second output is viable.
use super::*;

/// How the repair obtained the HEVC depth.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RepairConfidence {
    /// No applicable HEVC depth was selected.
    #[default]
    Unavailable,
    /// The repair found evidence confirming the selected depth.
    Verified,
    /// The repair estimated depth from available evidence.
    Inferred,
    /// The available evidence leaves more than one plausible interpretation.
    Uncertain,
    /// The user's setting determined the depth.
    Manual,
}

impl RepairConfidence {
    /// Return a short display label for this confidence category.
    pub fn label(self) -> &'static str {
        match self {
            Self::Unavailable => "Not applicable",
            Self::Verified => "Verified",
            Self::Inferred => "Inferred",
            Self::Uncertain => "Uncertain",
            Self::Manual => "Manual",
        }
    }
}

impl RepairResult {
    /// A reusable, human-readable report for the desktop and CLI.
    pub fn report(&self) -> String {
        let mut lines = vec![self.text.clone()];
        lines.push(format!("Saved {}", self.path.display()));
        if let Some(d) = self.selected.and_then(RepairDepth::requested) {
            let label = self.confidence.label();
            lines.push(format!("HEVC depth · {d}-bit · {label}"));
        }
        if !self.evidence.is_empty() {
            lines.push(format!("Evidence · {}", self.evidence));
        }
        if let Some(stats) = &self.stats {
            lines.push(stats.summary());
        }
        let unused = self.discarded_bytes;
        lines.push(format!("Estimated unused input · {unused} bytes"));
        lines.join("\n")
    }
}

impl State {
    pub(in crate::repair) fn borrowed(&mut self) {
        self.uncertain = true;
        self.detail = "Bit depth uncertain (nearby recording)".into();
    }

    pub(super) fn confidence(&self) -> RepairConfidence {
        if self.selected.is_none() {
            RepairConfidence::Unavailable
        } else if self.uncertain {
            RepairConfidence::Uncertain
        } else if self.proven {
            RepairConfidence::Verified
        } else if self.manual {
            RepairConfidence::Manual
        } else {
            RepairConfidence::Inferred
        }
    }
}
