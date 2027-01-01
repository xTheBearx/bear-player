//! Bound the saved queue and keep only local paths in session recovery.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub(super) const MAX_ITEMS: usize = 4096;
const MAX_PATH_BYTES: usize = 1 << 20;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    pub(super) files: Vec<PathBuf>,
    pub(super) index: usize,
    pub(super) seconds: f64,
}

fn local_name(path: &Path) -> bool {
    let Some(name) = path.to_str() else {
        return false;
    };
    !name.is_empty()
        && !name.contains("://")
        && !name.replace('/', "\\").starts_with(r"\\")
        && !name.starts_with(r"\??\")
        && !name.chars().any(char::is_control)
        && !bear_player::system::needs_consent(path, Path::new(""))
}

impl Snapshot {
    // Bound copying on the event thread even for a huge playlist. Resolve
    // the working directory and filter addresses on the writer thread.
    pub(super) fn capture(list: &[PathBuf], index: usize, seconds: f64) -> Option<Self> {
        let current = list.get(index)?;
        if !seconds.is_finite() || seconds < 0. {
            return None;
        }
        let bytes = || list.iter().map(|p| p.as_os_str().len()).sum::<usize>();
        let large = list.len() > MAX_ITEMS || bytes() > MAX_PATH_BYTES;
        if large && current.as_os_str().len() > MAX_PATH_BYTES {
            return None;
        }
        Some(Self {
            files: if large {
                vec![current.clone()]
            } else {
                list.to_vec()
            },
            index: if large { 0 } else { index },
            seconds,
        })
    }

    pub(super) fn local(mut self) -> Option<Self> {
        let mut index = None;
        let mut files = vec![];
        let mut left = MAX_PATH_BYTES;
        for (i, path) in self.files.into_iter().enumerate() {
            if local_name(&path)
                && let Ok(path) = std::path::absolute(path)
                && local_name(&path)
            {
                left = left.checked_sub(path.as_os_str().len())?;
                if self.index == i {
                    index = Some(files.len());
                }
                files.push(path);
            }
        }
        self.files = files;
        self.index = index.unwrap_or(0);
        if index.is_none() {
            self.seconds = 0.;
        }
        (!self.files.is_empty()).then_some(self)
    }

    pub(super) fn valid(&self) -> bool {
        self.index < self.files.len()
            && self.files.len() <= MAX_ITEMS
            && self.seconds.is_finite()
            && self.seconds >= 0.
            && self.files.iter().all(|p| p.is_absolute() && local_name(p))
    }
}
