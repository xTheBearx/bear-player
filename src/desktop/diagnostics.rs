//! Open a local folder without blocking playback on a file manager.
mod log;
pub(super) use log::Log;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(super) struct Folder(Option<Receiver<bool>>);

impl Folder {
    pub(super) fn open(&mut self, file: Option<&Path>) -> Result<(), &'static str> {
        let dir = file
            .and_then(Path::parent)
            .ok_or("No diagnostics folder in private mode")?;
        let path = dir.join("diagnostics");
        let (tx, rx) = mpsc::channel();
        let task = std::thread::Builder::new().spawn(move || {
            let shown = manager().is_some_and(|cmd| open_folder(&path, cmd));
            let _ = tx.send(shown);
        });
        task.map_err(|_| "Could not start the file manager")?;
        self.0 = Some(rx);
        Ok(())
    }
    pub(super) fn poll(&mut self) -> Result<(), &'static str> {
        let Some(rx) = &self.0 else { return Ok(()) };
        let result = match rx.try_recv() {
            Ok(true) => Ok(()),
            Err(TryRecvError::Empty) => return Ok(()),
            _ => Err("Could not open the diagnostics folder"),
        };
        self.0 = None;
        result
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

#[test]
fn diagnostics_need_a_profile_and_report_a_failed_open_once() {
    let mut folder = Folder::default();
    assert_eq!(
        folder.open(None),
        Err("No diagnostics folder in private mode")
    );
    assert!(folder.0.is_none());
    let (tx, rx) = mpsc::channel();
    folder.0 = Some(rx);
    assert!(folder.poll().is_ok() && folder.0.is_some());
    tx.send(false).unwrap();
    assert_eq!(folder.poll(), Err("Could not open the diagnostics folder"));
    assert!(folder.0.is_none() && folder.poll().is_ok());
}
