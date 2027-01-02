//! Ordered desktop I/O. Only delivery closures touch the live player.

mod import;
use super::*;
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

type Reply = Box<dyn FnOnce(&mut Player) + Send>;
type Work = Box<dyn FnOnce() -> Reply + Send>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    History,
    Settings,
    Preferences,
    Privacy,
    Discovery,
    Import,
    Save,
}

#[derive(Default)]
pub(super) struct Storage {
    pending: VecDeque<(Kind, Work)>,
    deferred: VecDeque<Reply>,
    active: Option<(Kind, mpsc::Receiver<Reply>)>,
    cancel: Arc<AtomicBool>,
    privacy: u64,
}

impl Storage {
    fn queue(&mut self, kind: Kind, job: Work) -> Result<(), String> {
        use Kind::*;
        // Reserve one slot each for final profile state and deletion.
        if !matches!(kind, Save | Import) {
            self.pending.retain(|(k, _)| *k != kind);
        }
        if kind == Privacy {
            self.pending
                .retain(|(k, _)| !matches!(k, History | Settings));
        }
        let held = if kind == Import {
            self.deferred.len()
        } else {
            0
        };
        if matches!(kind, Save | Import) && self.pending.len() + held >= 16 {
            return Err("Storage is busy. Retry when saving finishes.".into());
        }
        self.pending.push_back((kind, job));
        self.start()
    }

    fn start(&mut self) -> Result<(), String> {
        if self.active.is_some() {
            return Ok(());
        }
        let Some((kind, job)) = self.pending.pop_front() else {
            return Ok(());
        };
        let rx = job::spawn("bear-storage", job)
            .map_err(|e| format!("Cannot start storage worker · {e}"))?;
        self.active = Some((kind, rx));
        Ok(())
    }

    fn poll(&mut self) -> Result<Option<(Kind, Reply)>, String> {
        self.start()?;
        let Some((kind, rx)) = &self.active else {
            return Ok(None);
        };
        let reply = rx.try_recv();
        if matches!(reply, Err(mpsc::TryRecvError::Empty)) {
            return Ok(None);
        }
        let kind = *kind;
        self.active = None;
        reply
            .map(|done| Some((kind, done)))
            .map_err(|_| "Storage worker stopped. Retry.".into())
    }

    fn busy(&self) -> bool {
        self.active.is_some() || !self.pending.is_empty()
    }

    fn cancel_reads(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.cancel = Arc::default();
        self.deferred.clear();
        self.pending.retain(|(k, _)| *k != Kind::Import);
    }
}

impl Player {
    pub(super) fn schedule<T: Send + 'static>(
        &mut self,
        kind: Kind,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Player, T) + Send + 'static,
    ) -> Result<(), String> {
        self.ui.storage.queue(
            kind,
            Box::new(move || {
                let value = work();
                Box::new(move |p| done(p, value))
            }),
        )
    }

    fn hold_imports(&self) -> bool {
        self.ui
            .menu
            .is_some_and(|m| m != Menu::Playlist && view::modal(m))
    }

    pub(super) fn storage_tick(&mut self) {
        // A late playlist prompt must not displace a modal decision.
        // Keep processing writes, especially a Save requested by that dialog.
        let hold = self.hold_imports();
        let io = &mut self.ui.storage;
        if !hold && let Some(apply) = io.deferred.pop_front() {
            // A completed write and other deferred imports can share this wake.
            apply(self);
            crate::wake::invalidate();
            crate::wake::notify();
            return;
        }
        match io.poll() {
            Ok(Some((Kind::Import, apply))) if hold => io.deferred.push_back(apply),
            Ok(Some((kind, apply))) => {
                apply(self);
                if !matches!(kind, Kind::History | Kind::Settings) {
                    crate::wake::invalidate();
                }
            }
            Err(e) => self.msg = e,
            Ok(None) => return,
        }
        // The last result may be the only event. Start queued work on
        // the next pass, after its predecessor's delivery has taken effect.
        let io = &self.ui.storage;
        if io.active.is_none() && !io.pending.is_empty() {
            crate::wake::notify();
        }
    }

    pub(crate) fn drain_storage(&mut self) -> Result<(), String> {
        let start = Instant::now();
        while self.ui.storage.busy()
            || (!self.hold_imports() && !self.ui.storage.deferred.is_empty())
        {
            if start.elapsed() > Duration::from_secs(5) {
                return Err("Storage did not finish. Check saved changes.".into());
            }
            self.storage_tick();
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }

    pub(super) fn end_storage(&mut self) -> Result<(), String> {
        self.ui.storage.cancel_reads();
        self.drain_storage()
    }

    pub(super) fn store_snapshot(
        &mut self,
        kind: Kind,
        write: impl FnOnce() -> std::io::Result<()> + Send + 'static,
    ) {
        let status = self.schedule(kind, write, |p, result| {
            if let Err(e) = result {
                p.msg = format!("Cannot save changes · {e}");
            }
        });
        if let Err(e) = status {
            self.msg = e;
        }
    }

    pub(super) fn queue_history(&mut self, flush: bool) {
        if !self.ui.history.keep || self.ui.history.file.is_none() {
            return;
        }
        let history = self.ui.history.clone();
        self.store_snapshot(Kind::History, move || {
            if flush {
                history.write()
            } else {
                history.write_soon()
            }
        });
    }

    pub(super) fn change_recent(&mut self, on: bool) {
        let s = &mut self.ui.storage;
        if on && s.privacy_busy() {
            self.msg = "Wait for Recent to finish, then retry".into();
            return;
        }
        s.privacy = s.privacy.wrapping_add(1);
        let id = s.privacy;
        self.ui.history.keep = false;
        if !on {
            self.ui.history.recent.clear();
        }
        let mut snapshot = self.ui.history.clone();
        let run = move || snapshot.remember(on).map(|()| snapshot);
        let result = self.schedule(Kind::Privacy, run, move |p, result| {
            if p.ui.storage.privacy != id {
                return;
            }
            match result {
                Ok(saved) => p.recent_changed(saved),
                Err(e) => p.msg = format!("Recent failed · {e}"),
            }
        });
        if let Err(e) = result {
            self.msg = e;
        }
    }

    fn recent_changed(&mut self, saved: History) {
        let current = &mut self.ui.history;
        current.keep = saved.keep;
        current.leftover = false;
        for row in saved.recent {
            if current.recent.len() < 20 && !current.recent.iter().any(|r| r.0 == row.0) {
                current.recent.push(row);
            }
        }
        self.store();
        if saved.keep {
            self.remember();
        }
    }

    pub(super) fn clear_recent(&mut self) {
        let s = &mut self.ui.storage;
        s.privacy = s.privacy.wrapping_add(1);
        self.ui.history.recent.clear();
        self.ui.history.leftover = false;
        let mut snapshot = self.ui.history.clone();
        self.store_snapshot(Kind::Privacy, move || {
            snapshot.forget()?;
            snapshot.save()
        });
    }

    pub(super) fn save_playlist(
        &mut self,
        path: PathBuf,
        list: Vec<PathBuf>,
        target: library::SaveTarget,
    ) {
        let write = move || (files::save(&path, &list), list);
        self.msg = "Saving playlist…".into();
        let status = self.schedule(Kind::Save, write, move |p, (result, saved)| {
            let current = p.ui.lib.matches_target(&target) && saved == p.list;
            if result.is_ok() && current {
                p.playlist_saved();
            } else {
                p.save_cancelled();
            }
            let ok = result.is_ok();
            let text = match result {
                Ok(()) if current => "Playlist saved".into(),
                Ok(()) => "Previous playlist saved".into(),
                Err(e) => format!("Cannot save playlist · {e}"),
            };
            p.note_result(ok, text);
        });
        if let Err(e) = status {
            self.save_cancelled();
            self.msg = e;
        }
    }
}

impl Storage {
    fn privacy_busy(&self) -> bool {
        self.active.as_ref().is_some_and(|v| v.0 == Kind::Privacy)
            || self.pending.iter().any(|v| v.0 == Kind::Privacy)
    }
}

#[cfg(test)]
pub(super) mod tests;
