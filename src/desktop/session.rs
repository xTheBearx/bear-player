//! Offer the last interrupted local queue only after an explicit opt-in.
use super::*;
use journal::{Reply, Request, State, Worker};
use snapshot::Snapshot;
use std::sync::mpsc::TryRecvError;
#[cfg(test)]
use {snapshot::MAX_ITEMS, std::path::Path};

mod journal;
mod snapshot;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::exercise;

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
        // The writer can acknowledge a checkpoint and a user request
        // together. Consume both before the window sleeps again.
        let mut message = None;
        while let Some(worker) = &self.worker {
            let update = match worker.replies.try_recv() {
                Ok(Reply::Ready(result)) => {
                    let prior = (self.enabled(), self.available());
                    let notice = self.ready(result);
                    if prior != (self.enabled(), self.available()) {
                        crate::wake::invalidate();
                    }
                    notice
                }
                Ok(Reply::Saved(result)) => {
                    self.writing = false;
                    result.err().map(|e| format!("Session error · {e}"))
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    *self = Self::default();
                    return Some("Session writer stopped".into());
                }
            };
            message = update.or(message);
        }
        message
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

    pub(super) fn deadline(&self) -> Option<Duration> {
        if self.waiting || self.writing || !matches!(self.state, State::On) {
            return None;
        }
        let remaining = |last: Instant| Duration::from_secs(10).saturating_sub(last.elapsed());
        Some(self.last.map_or(Duration::ZERO, remaining))
    }

    fn due(&self) -> bool {
        self.deadline() == Some(Duration::ZERO)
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
