//! Capture dialog intent and apply its asynchronous reply once.

use super::*;

impl Player {
    pub(super) fn dialog(&mut self, d: Dialog) {
        let empty = self.list.is_empty() && !self.ui.lib.edited();
        if empty && matches!(d, Dialog::Save | Dialog::Healthy) {
            self.msg = match d {
                Dialog::Save => "Nothing to save",
                _ => "Open the damaged file first",
            }
            .into();
            return;
        }
        if self.ui.asking.is_some() {
            self.msg = "A file dialog is still open, perhaps behind another window".into();
            return;
        }
        // The film goes on, and the window answers, while the dialog is open.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(files::choose(d)));
        self.ui.asking = Some(Asking {
            dialog: d,
            answer: rx,
            target: self.ui.lib.save_target(),
            list: self.list.clone(),
            file: self.list.get(self.idx).cloned(),
        })
    }
    /// Take what was chosen in the file dialog.
    pub(super) fn answer(&mut self) {
        let Some(asking) = &self.ui.asking else {
            return;
        };
        let chosen = match asking.answer.try_recv() {
            Ok(v) => v,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("The file dialog failed".into()),
        };
        let Some(Asking {
            dialog: d,
            list,
            target,
            file,
            ..
        }) = self.ui.asking.take()
        else {
            return;
        };
        if d == Dialog::Save && chosen.is_err() {
            self.save_cancelled();
        }
        match chosen {
            Ok(v) if v.is_empty() && d == Dialog::Save => self.save_cancelled(),
            Ok(v) if v.is_empty() => (),
            Ok(v) if d == Dialog::Save => {
                self.save_playlist(v[0].clone(), list, target);
            }
            Ok(mut v) if d == Dialog::Healthy => self.repair(file, v.remove(0)),
            Ok(mut v) if d == Dialog::Compare => {
                self.msg = if self.media.as_ref().is_some_and(|m| m.video) {
                    self.ui.compare.open(v.remove(0));
                    "Opening comparison…"
                } else {
                    "Play a video before comparing"
                }
                .into()
            }
            Ok(_) if !self.ui.lib.matches_target(&target) => {
                self.msg = "Queue changed. Choose files again.".into();
            }
            Ok(v) => self.ingest(
                v,
                !matches!(d, Dialog::Add | Dialog::AddFolder | Dialog::Subtitle),
            ),
            Err(e) => self.msg = e,
        }
    }
}
