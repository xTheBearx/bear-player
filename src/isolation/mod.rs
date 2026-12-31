//! A fresh copy of this executable per open file. Only the parent selects
//! paths. No frame is decoded until OS restrictions and the job limits are set.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;
#[cfg(any(windows, test))]
mod windows_env;

use std::{
    fs::File,
    io::{self, Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const SWITCH: &str = "--bear-decoder-worker-v1";
const MEMORY: usize = 3 * 1024 * 1024 * 1024;
pub const OPEN: Duration = Duration::from_secs(90);
pub const STEP: Duration = Duration::from_secs(20);

pub fn child_requested() -> bool {
    std::env::args_os().nth(1).is_some_and(|v| v == SWITCH)
}

#[cfg(target_os = "linux")]
fn input() -> io::Result<File> {
    linux::close_inherited()?;
    let file = linux::input()?;
    linux::restrict(MEMORY)?;
    Ok(file)
}
#[cfg(windows)]
fn input() -> io::Result<File> {
    windows::input()
}

#[cfg(not(any(target_os = "linux", windows)))]
fn input() -> io::Result<File> {
    Err(io::Error::other("Unsupported worker platform"))
}

pub fn child(
    serve: impl FnOnce(File) -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    let file = input().map_err(|e| format!("Cannot isolate the decoder: {e}"))?;
    // Use a normal worker stack even for codecs with large local tables.
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || serve(file))
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "Decoder stopped".to_owned())?
}

#[cfg(not(windows))]
type Process = std::process::Child;
#[cfg(windows)]
use windows::Process;

type Pipes = (Process, Box<dyn Write + Send>, Box<dyn Read + Send>);
fn spawn(file: &File) -> io::Result<Pipes> {
    #[cfg(target_os = "linux")]
    {
        use std::process::{Command, Stdio};
        let mut cmd = Command::new(executable()?);
        cmd.arg(SWITCH)
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        linux::inherit(&mut cmd, file)?;
        let mut process = cmd.spawn()?;
        let send = process.stdin.take().unwrap();
        let recv = process.stdout.take().unwrap();
        linux::enlarge(&recv);
        Ok((process, Box::new(send), Box::new(recv)))
    }
    #[cfg(windows)]
    {
        let (p, w, r) = windows::spawn(SWITCH, MEMORY, file)?;
        Ok((p, Box::new(w), Box::new(r)))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    Err(io::Error::other("Unsupported worker platform"))
}
#[cfg(target_os = "linux")]
fn executable() -> io::Result<std::path::PathBuf> {
    #[cfg(test)]
    if let Some(p) = std::env::var_os("BEAR_TEST_WORKER") {
        return Ok(p.into());
    }
    std::env::current_exe()
}

type ActiveRequest = (Instant, Arc<AtomicBool>);

pub struct Session {
    send: Box<dyn Write + Send>,
    recv: Box<dyn Read + Send>,
    active: Arc<Mutex<Option<ActiveRequest>>>,
    timeout: Arc<AtomicBool>,
    closing: mpsc::Sender<()>,
    monitor: Option<std::thread::JoinHandle<()>>,
}

fn terminate(p: &mut Process) {
    let _ = p.kill();
    let _ = p.wait();
}
impl Session {
    pub fn start(file: &File) -> Result<Self, String> {
        let (process, send, recv) =
            spawn(file).map_err(|e| format!("Could not start the isolated decoder: {e}"))?;
        let (closing, closed) = mpsc::channel();
        let mut session = Self {
            send,
            recv,
            active: Arc::default(),
            timeout: Arc::default(),
            closing,
            monitor: None,
        };
        let active = session.active.clone();
        let timeout = session.timeout.clone();
        // A separate thread can stop a worker even if a pipe read is blocked.
        // No timer runs while the UI is paused or its output queue is full.
        struct Guard(Process);
        impl Drop for Guard {
            fn drop(&mut self) {
                terminate(&mut self.0)
            }
        }
        let guard = Guard(process);
        session.monitor = Some(
            std::thread::Builder::new()
                .name("bear-watch".into())
                .spawn(move || {
                    let _guard = guard;
                    while let Err(mpsc::RecvTimeoutError::Timeout) =
                        closed.recv_timeout(Duration::from_millis(40))
                    {
                        if let Some((end, cancel)) = &*active.lock().unwrap() {
                            if cancel.load(Ordering::Relaxed) {
                                break;
                            }
                            if Instant::now() >= *end {
                                timeout.store(true, Ordering::Release);
                                break;
                            }
                        }
                    }
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(session)
    }
    pub fn request<T>(
        &mut self,
        limit: Duration,
        cancel: &Arc<AtomicBool>,
        run: impl FnOnce(&mut dyn Write, &mut dyn Read) -> io::Result<T>,
    ) -> Result<T, crate::playback_failure::Failure> {
        use crate::playback_failure::Failure;
        *self.active.lock().unwrap() = Some((Instant::now() + limit, cancel.clone()));
        let result = run(&mut self.send, &mut self.recv);
        *self.active.lock().unwrap() = None;
        if cancel.load(Ordering::Relaxed) {
            return Err(Failure::Cancelled);
        }
        if self.timeout.load(Ordering::Acquire) {
            return Err(Failure::Timeout);
        }
        result.map_err(|e| Failure::Stopped(format!("Isolated decoder stopped: {e}")))
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.closing.send(());
        if let Some(m) = self.monitor.take() {
            let _ = m.join();
        }
    }
}
