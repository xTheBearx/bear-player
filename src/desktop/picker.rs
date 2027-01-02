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
        let Ok(rx) = job::spawn("file dialog", move || files::choose(d)) else {
            self.msg = "The file dialog failed".into();
            if d == Dialog::Save {
                self.save_cancelled();
            }
            return;
        };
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

        if let Some(request) = self.ui.asking.take() {
            self.apply_picker_result(request, chosen);
        }
    }
    fn apply_picker_result(&mut self, request: Asking, chosen: Result<Vec<PathBuf>, String>) {
        let d = request.dialog;
        let mut files = match chosen {
            Ok(v) if !v.is_empty() => v,
            result => {
                if d == Dialog::Save {
                    self.save_cancelled();
                }
                if let Err(e) = result {
                    self.msg = e;
                }
                return;
            }
        };
        match d {
            Dialog::Save => self.save_playlist(files.remove(0), request.list, request.target),
            Dialog::Healthy => self.repair(request.file, files.remove(0)),
            Dialog::Compare => self.compare_choice(files.remove(0)),
            _ if !self.ui.lib.matches_target(&request.target) => {
                self.msg = "Queue changed. Choose files again.".into();
            }
            _ => self.ingest(
                files,
                !matches!(d, Dialog::Add | Dialog::AddFolder | Dialog::Subtitle),
            ),
        }
    }
    fn compare_choice(&mut self, file: PathBuf) {
        self.msg = if self.media.as_ref().is_some_and(|m| m.source.video) {
            self.ui.compare.open(file);
            "Opening comparison…"
        } else {
            "Play a video before comparing"
        }
        .into()
    }
}
