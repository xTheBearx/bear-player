//! Open a local folder without blocking playback on a file manager.
mod log;
use super::Player;
pub(super) use log::Log;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(super) struct Folder(Option<Receiver<bool>>);

impl Player {
    pub(super) fn open_diagnostics(&mut self) {
        let file = self.ui.history.file.as_deref();
        let Some(dir) = file.and_then(Path::parent) else {
            self.msg = "No diagnostics folder in private mode".into();
            return;
        };
        let path = dir.join("diagnostics");
        let (tx, rx) = mpsc::channel();
        let task = std::thread::Builder::new().spawn(move || {
            let shown = manager().is_some_and(|cmd| open_folder(&path, cmd));
            let _ = tx.send(shown);
        });
        if task.is_ok() {
            self.ui.folder.0 = Some(rx);
        } else {
            self.msg = "Could not start the file manager".into();
        }
    }

    pub(super) fn poll_diagnostics(&mut self) {
        let Some(rx) = &self.ui.folder.0 else { return };
        match rx.try_recv() {
            Ok(true) => (),
            Err(TryRecvError::Empty) => return,
            _ => self.msg = "Could not open the diagnostics folder".into(),
        }
        self.ui.folder.0 = None;
    }
}

#[cfg(windows)]
fn manager() -> Option<Command> {
    // Explorer lives one level above the system tools in System32.
    let path = bear_player::system::program("cmd");
    let dir = Path::new(path.get_program()).parent()?.parent()?;
    dir.is_absolute()
        .then(|| Command::new(dir.join("explorer.exe")))
}

#[cfg(not(windows))]
fn manager() -> Option<Command> {
    Some(bear_player::system::program("/usr/bin/xdg-open"))
}

fn open_folder(path: &Path, mut command: Command) -> bool {
    if !path.is_absolute() || std::fs::create_dir_all(path).is_err() {
        return false;
    }
    if !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return false;
    }
    command
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Explorer may hand off to an existing process and return 1.
    command
        .status()
        .is_ok_and(|s| s.success() || cfg!(windows) && s.code() == Some(1))
}

#[test]
fn missing_file_manager_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let missing = Command::new(dir.path().join("missing"));
    assert!(!open_folder(dir.path(), missing));
}
