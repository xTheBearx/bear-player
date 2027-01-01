//! Export the A–B loop beside its source on one cancellable worker.
use super::*;
use std::{
    fs::File,
    io::{self, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

mod avi;
mod exact;
mod render;
#[cfg(test)]
mod tests;

const LIMIT: u64 = 512 << 20;
const TOO_LARGE: &str = "Clip exceeds 512 MiB · shorten the loop";
type ResultOf<T> = io::Result<T>;
type Format = ResultOf<&'static str>;

#[derive(Default)]
pub(super) struct Segment {
    pending: Option<JoinHandle<ResultOf<PathBuf>>>,
    cancel: Arc<AtomicBool>,
}

impl Segment {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
}

impl Drop for Segment {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct Clip {
    path: PathBuf,
    start: f64,
    end: f64,
    track: usize,
    cancel: Arc<AtomicBool>,
}

fn local(path: &Path) -> bool {
    let name = path.to_string_lossy();
    !name.contains("://")
        && !name.replace('/', "\\").starts_with(r"\\")
        && !bear_player::system::needs_consent(path, Path::new(""))
        && !matches!(extension(path).as_str(), "dvd" | "ifo")
}

impl Clip {
    fn selected(p: &Player) -> Option<Self> {
        let [Some(start), Some(end)] = p.marks else {
            return None;
        };
        let media = p.media.as_ref()?;
        let path = p.list.get(p.idx)?;
        if media.source.live || media.source.still || !local(path) {
            return None;
        }
        if !(0. <= start && start < end && end <= media.duration()) {
            return None;
        }
        Some(Self {
            path: path.clone(),
            start,
            end,
            track: p.ui.audio_index,
            cancel: Arc::default(),
        })
    }

    fn check(&self) -> ResultOf<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("Export cancelled"));
        }
        Ok(())
    }

    fn export(self) -> ResultOf<PathBuf> {
        let _working = engine::Working::new();
        self.check()?;
        let source = std::path::absolute(&self.path)?;
        if !local(&source) {
            return Err(io::Error::other("Choose a local file"));
        }
        let dir = source.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        let extension = match exact::copy(&self, temp.as_file_mut())? {
            Some(extension) => extension,
            None => {
                let stop = self.cancel.clone();
                let worker = engine::for_export(&source, self.track, stop);
                let media = worker.map_err(io::Error::other)?;
                render::export(&self, temp.as_file_mut(), media)?
            }
        };
        temp.as_file().sync_all()?;
        self.check()?;
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        let time = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
        let name = format!("{stem}-clip-{}.{extension}", time.as_millis());
        let dest = dir.join(name);
        temp.persist_noclobber(&dest).map_err(|e| e.error)?;
        Ok(dest)
    }
}

impl Player {
    pub(super) fn can_export_segment(&self) -> bool {
        self.ui.segment.busy() || Clip::selected(self).is_some()
    }

    pub(super) fn segment_export(&mut self) {
        if self.ui.segment.busy() {
            self.ui.segment.cancel.store(true, Ordering::Relaxed);
            self.msg = "Cancelling clip export…".into();
            return;
        }
        let Some(clip) = Clip::selected(self) else {
            self.msg = "Set A and B on a local audio or video file".into();
            return;
        };
        let task = std::thread::Builder::new().name("clip export".into());
        self.ui.segment.cancel = clip.cancel.clone();
        match task.spawn(move || clip.export()) {
            Ok(job) => {
                self.ui.segment.pending = Some(job);
                self.msg = "Exporting clip…".into();
            }
            Err(e) => self.msg = e.to_string(),
        }
    }

    pub(super) fn segment_tick(&mut self) {
        let job = &mut self.ui.segment.pending;
        if let Some(task) = job.take_if(|t| t.is_finished()) {
            self.msg = match task.join() {
                Ok(Ok(path)) => format!("Saved {}", path.display()),
                Ok(Err(e)) => format!("Clip · {e}"),
                Err(_) => "Clip export interrupted".into(),
            }
        }
    }
}
