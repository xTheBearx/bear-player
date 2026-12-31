//! Offer the last interrupted local queue only after an explicit opt-in.
use super::*;
use journal::{Reply, Request, State, Worker};
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::mpsc::TryRecvError};

mod journal;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::exercise;

const MAX_ITEMS: usize = 4096;
const MAX_PATH_BYTES: usize = 1 << 20;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    files: Vec<PathBuf>,
    index: usize,
    seconds: f64,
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
    fn capture(list: &[PathBuf], index: usize, seconds: f64) -> Option<Self> {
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

    fn local(mut self) -> Option<Self> {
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

    fn valid(&self) -> bool {
        self.index < self.files.len()
            && self.files.len() <= MAX_ITEMS
            && self.seconds.is_finite()
            && self.seconds >= 0.
            && self.files.iter().all(|p| p.is_absolute() && local_name(p))
    }
}

#[derive(Default)]
pub(super) struct Session {
    state: State,
    worker: Option<Worker>,
    notice: bool,
    waiting: bool,
    writing: bool,
    last: Option<Instant>,
}

impl Session {
    pub(super) fn enabled(&self) -> bool {
        !matches!(self.state, State::Off)
    }

    pub(super) fn available(&self) -> bool {
        !self.waiting && matches!(self.state, State::Interrupted(_))
    }

    fn submit(&mut self, request: Request) -> Result<(), &'static str> {
        if self.waiting {
            return Err("Session recovery is busy");
        }
        let worker = self.worker.as_ref().ok_or("Recovery unavailable")?;
        let saving = matches!(request, Request::Save(_));
        worker
            .send
            .send(request)
            .map_err(|_| "Session writer stopped")?;
        if saving {
            self.writing = true;
            self.last = Some(Instant::now());
        } else {
            self.waiting = true;
        }
        Ok(())
    }

    fn poll(&mut self) -> Option<String> {
        let worker = self.worker.as_ref()?;
        match worker.replies.try_recv() {
            Ok(Reply::Ready(result)) => self.ready(result),
            Ok(Reply::Saved(result)) => {
                self.writing = false;
                result.err().map(|e| format!("Session error · {e}"))
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                *self = Self::default();
                Some("Session writer stopped".into())
            }
        }
    }

    fn ready(&mut self, result: Result<State, String>) -> Option<String> {
        self.waiting = false;
        let notice = std::mem::take(&mut self.notice);
        match result {
            Ok(state) => {
                self.state = state;
                self.last = None;
                let message = "Interrupted queue · Restore in Recent";
                if matches!(self.state, State::Damaged) {
                    return Some("Invalid session · Disable to clear".into());
                }
                (notice && self.available()).then(|| message.into())
            }
            Err(e) => Some(format!("Session error · {e}")),
        }
    }

    fn due(&self) -> bool {
        let interval = Duration::from_secs(10);
        !self.waiting
            && !self.writing
            && matches!(self.state, State::On)
            && self.last.is_none_or(|last| last.elapsed() >= interval)
    }
}

impl Player {
    pub(super) fn session_start(&mut self, explicit_args: bool) {
        let Some(file) = &self.ui.history.file else {
            return;
        };
        match Worker::start(file.with_file_name("recovery.json")) {
            Ok(worker) => {
                self.ui.session = Session {
                    worker: Some(worker),
                    notice: !explicit_args,
                    waiting: true,
                    ..Default::default()
                };
            }
            Err(e) => self.msg = format!("Session error · {e}"),
        }
    }

    pub(super) fn session_tick(&mut self) {
        if let Some(message) = self.ui.session.poll() {
            self.msg = message;
        }
        if self.ui.session.due() {
            let time = self.ui.lib.pending.unwrap_or(self.pos);
            let queue = Snapshot::capture(&self.list, self.idx, time);
            self.session_request(Request::Save(queue));
        }
    }

    pub(super) fn session_close(&mut self) {
        if let Some(worker) = std::mem::take(&mut self.ui.session).worker {
            let _ = worker.send.send(Request::Close);
            let _ = worker.handle.join();
        }
    }

    fn session_request(&mut self, request: Request) -> bool {
        if let Err(e) = self.ui.session.submit(request) {
            self.msg = e.into();
            return false;
        }
        true
    }

    pub(super) fn session_toggle(&mut self) {
        let request = if self.ui.session.enabled() {
            Request::Disable
        } else {
            Request::Enable
        };
        self.session_request(request);
    }

    pub(super) fn session_discard(&mut self) {
        if self.ui.session.available() {
            self.session_request(Request::Discard);
        }
    }

    pub(super) fn session_restore(&mut self) {
        if !self.ui.session.available() {
            return;
        }
        if !self.session_request(Request::Discard) {
            return;
        }
        let state = std::mem::replace(&mut self.ui.session.state, State::On);
        let State::Interrupted(queue) = state else {
            return;
        };
        if self.list.is_empty() {
            self.cancel_import();
            self.clear();
            self.ui.lib.filter = 0;
            self.ui.lib.query.clear();
        } else {
            self.switch_tab(None);
        }
        self.list = queue.files;
        self.load(queue.index);
        if self.idx == queue.index {
            self.ui.lib.pending = Some(queue.seconds);
        }
    }
}
