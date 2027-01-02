//! A request has its own channel, cancellation flag and transfer counter.
use super::{config::Result, manifest::Release};
use std::io::Read;
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

const FAILED: &str = "GitHub request failed";
const CANCEL: &str = "Update cancelled";

pub(super) enum Event {
    Checked(String, Option<Release>),
    Manual,
    Opened,
    Downloading(u64),
    Verifying,
    Ready(Sender<()>),
    Started,
}

#[derive(Default)]
struct Progress {
    stop: AtomicBool,
    bytes: AtomicUsize,
}

pub(super) struct Task {
    progress: Arc<Progress>,
    responses: Receiver<Result<Event>>,
}

pub(super) struct Worker {
    progress: Arc<Progress>,
    send: Sender<Result<Event>>,
}

impl Drop for Task {
    fn drop(&mut self) {
        self.progress.stop.store(true, Ordering::Release);
    }
}

impl Task {
    pub fn start<F>(f: F) -> Result<Self>
    where
        F: FnOnce(&Worker) -> Result<Event> + Send + 'static,
    {
        let (send, responses) = channel();
        let progress = Arc::new(Progress::default());
        let worker = Worker {
            progress: progress.clone(),
            send,
        };
        std::thread::Builder::new()
            .name("update".into())
            .spawn(move || {
                let _wake = crate::wake::on_drop();
                let output = worker;
                let _ = output.send.send(f(&output));
            })
            .map_err(|_| "Cannot start the update check")?;
        Ok(Self {
            progress,
            responses,
        })
    }

    pub fn bytes(&self) -> usize {
        self.progress.bytes.load(Ordering::Relaxed)
    }

    pub fn receive(&self) -> Option<Result<Event>> {
        match self.responses.try_recv() {
            Ok(event) => Some(event),
            Err(TryRecvError::Empty) => None,
            Err(_) => Some(Err("Update interrupted")),
        }
    }
}

impl Worker {
    pub fn active(&self) -> Result<()> {
        if self.progress.stop.load(Ordering::Acquire) {
            Err(CANCEL)
        } else {
            Ok(())
        }
    }

    pub fn report(&self, event: Event) -> Result<()> {
        self.active()?;
        self.send.send(Ok(event)).map_err(|_| CANCEL)?;
        crate::wake::notify();
        Ok(())
    }

    /// Only an explicit decision on the window thread can release this gate.
    pub fn handoff(&self) -> Result<()> {
        let (send, decision) = channel();
        self.report(Event::Ready(send))?;
        decision.recv().map_err(|_| CANCEL)?;
        self.active()
    }

    pub fn fetch(&self, url: &str, limit: u64) -> Result<Vec<u8>> {
        self.active()?;
        let mut child = request(url)?;
        let output = child.stdout.take().ok_or(FAILED)?;
        self.progress.bytes.store(0, Ordering::Relaxed);
        let (status, mut bytes) = std::thread::scope(|scope| {
            let reader = scope.spawn(|| self.read(output, limit));
            let status = self.wait(&mut child)?;
            let bytes = reader.join().map_err(|_| FAILED)??;
            Ok::<_, &'static str>((status, bytes))
        })?;
        let missing = status.code() == Some(22) && bytes == b"404";
        if missing && url.ends_with("/releases/latest") {
            return Err("No stable release published");
        }
        if !status.success() || !bytes.ends_with(b"200") {
            return Err(FAILED);
        }
        bytes.truncate(bytes.len() - 3);
        Ok(bytes)
    }

    fn wait(&self, child: &mut Child) -> Result<std::process::ExitStatus> {
        loop {
            if let Err(e) = self.active() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
            if let Some(status) = child.try_wait().map_err(|_| FAILED)? {
                return Ok(status);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn read(&self, mut output: impl Read, limit: u64) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        let mut block = [0; 32_768];
        loop {
            self.active()?;
            let n = output.read(&mut block).map_err(|_| FAILED)?;
            if n == 0 {
                return Ok(bytes);
            }
            if (bytes.len() + n) as u64 > limit + 3 {
                return Err(FAILED);
            }
            bytes.extend_from_slice(&block[..n]);
            self.progress.bytes.store(bytes.len(), Ordering::Relaxed);
        }
    }
}

fn request(url: &str) -> Result<Child> {
    bear_player::system::program("curl")
        .args([
            "--disable",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "-fsSL",
            "--write-out",
            "%{http_code}",
            "--max-redirs",
            "5",
            "--connect-timeout",
            "10",
            "--max-time",
            "120",
            "--user-agent",
            concat!("Bear-Player/", env!("CARGO_PKG_VERSION")),
            url,
        ])
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "Cannot start curl")
}
