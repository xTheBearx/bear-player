//! Keep crash recovery separate from Recent, with one writer per profile.
use super::snapshot::Snapshot;
use bear_player::system::read_text;
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
};

// A missing journal opts out. JSON null opts in with a clean shutdown.
#[derive(Default)]
pub(super) enum State {
    #[default]
    Off,
    On,
    Interrupted(Snapshot),
    Damaged,
}

pub(super) enum Request {
    Enable,
    Disable,
    Discard,
    Save(Option<Snapshot>),
    Close,
}

pub(super) enum Reply {
    Ready(Result<State, String>),
    Saved(Result<(), String>),
}

pub(super) struct Worker {
    pub send: Sender<Request>,
    pub replies: Receiver<Reply>,
    pub handle: JoinHandle<()>,
}

impl Worker {
    pub fn start(path: PathBuf) -> io::Result<Self> {
        let (send, requests) = mpsc::channel();
        let (tx, replies) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("session recovery".into())
            .spawn(move || {
                let _wake = crate::wake::on_drop();
                Journal::new(path).run(requests, tx);
            })?;
        Ok(Self {
            send,
            replies,
            handle,
        })
    }
}

struct Journal {
    path: PathBuf,
    owner: Option<File>,
    // Leave an earlier interruption alone until the user decides.
    previous: Option<String>,
}

impl Drop for Journal {
    fn drop(&mut self) {
        self.release();
    }
}

impl Journal {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            owner: None,
            previous: None,
        }
    }

    fn run(mut self, requests: Receiver<Request>, reply: Sender<Reply>) {
        if reply.send(Reply::Ready(self.read())).is_ok() {
            crate::wake::notify();
        }
        for request in requests {
            let result = match request {
                Request::Save(queue) => Reply::Saved(self.save(queue)),
                Request::Enable => Reply::Ready(self.enable()),
                Request::Disable => Reply::Ready(self.disable()),
                Request::Discard => {
                    let cleared = self.save(None).map(|()| State::On);
                    Reply::Ready(cleared)
                }
                Request::Close => {
                    if self.previous.is_some() {
                        let _ = self.save(None);
                    }
                    break;
                }
            };
            if reply.send(result).is_err() {
                break;
            }
            crate::wake::notify();
        }
    }

    fn claim(&mut self) -> Result<(), String> {
        if self.owner.is_some() {
            return Ok(());
        }
        let path = self.path.with_extension("lock");
        let file = lock_file(&path).map_err(|e| e.to_string())?;
        file.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => "Recovery in use".into(),
            fs::TryLockError::Error(e) => e.to_string(),
        })?;
        self.owner = Some(file);
        remove(&self.path.with_extension("json.tmp"))
    }

    fn release(&mut self) {
        // Closing one descriptor need not release a shared file lock.
        // Unlock only when this writer has finished using the journal.
        if let Some(file) = self.owner.take() {
            let _ = file.unlock();
        }
    }

    fn read(&mut self) -> Result<State, String> {
        if !self.path.try_exists().map_err(|e| e.to_string())? {
            return Ok(State::Off);
        }
        self.claim()?;
        let text = read_text(&self.path, 8 << 20)?;
        match serde_json::from_str::<Option<Snapshot>>(&text) {
            Ok(Some(queue)) if queue.valid() => Ok(State::Interrupted(queue)),
            Ok(None) => {
                self.previous = Some(text);
                Ok(State::On)
            }
            _ => Ok(State::Damaged),
        }
    }

    fn enable(&mut self) -> Result<State, String> {
        self.claim()?;
        // A second window may have enabled recovery since startup.
        if self.path.try_exists().map_err(|e| e.to_string())? {
            return self.read();
        }
        self.save(None)?;
        Ok(State::On)
    }

    fn disable(&mut self) -> Result<State, String> {
        self.claim()?;
        remove(&self.path)?;
        self.previous = None;
        self.release();
        Ok(State::Off)
    }

    fn save(&mut self, queue: Option<Snapshot>) -> Result<(), String> {
        self.claim()?;
        let queue = queue.and_then(Snapshot::local);
        let json = serde_json::to_string(&queue).map_err(|e| e.to_string())?;
        if self.previous.as_ref() != Some(&json) {
            replace(&self.path, &json).map_err(|e| e.to_string())?;
            self.previous = Some(json);
        }
        Ok(())
    }
}

fn lock_file(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
}

fn remove(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

// A fixed scratch name lets the next lock holder clean up even after a
// hard exit. Never follow an existing file when writing private paths.
fn replace(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let mut options = File::options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.create_new(true).write(true).open(&tmp)?;
    let written = file
        .write_all(text.as_bytes())
        .and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = remove(&tmp);
    }
    result
}

#[cfg(all(test, unix))]
#[test]
fn a_copied_descriptor_cannot_keep_restore_out_of_the_recent_menu() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("recovery.json");
    let mut writer = Journal::new(path.clone());
    writer.enable().unwrap();
    let queue = [root.path().join("film.mp4")];
    writer.save(Snapshot::capture(&queue, 0, 9.)).unwrap();

    // A concurrent child launch can retain the same open file description
    // between fork and exec. Keep that copy alive across the next startup.
    let inherited = writer.owner.as_ref().unwrap().try_clone().unwrap();
    let mut next = Journal::new(path);
    assert!(next.claim().is_err());
    drop(writer);
    assert!(matches!(next.read().unwrap(), State::Interrupted(_)));
    drop(inherited);

    let inherited = next.owner.as_ref().unwrap().try_clone().unwrap();
    next.disable().unwrap();
    let mut reopened = Journal::new(next.path.clone());
    assert!(matches!(reopened.enable().unwrap(), State::On));
    drop(inherited);
}
