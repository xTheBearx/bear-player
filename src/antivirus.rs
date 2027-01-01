//! Session-only, optional local scanning. A failed or unavailable scan never
//! grants permission to start a decoder. Do not ask either scanner to clean.
use std::{
    fs::File,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
static ENABLED: AtomicBool = AtomicBool::new(false);
pub fn set(on: bool) {
    ENABLED.store(on, Ordering::Release);
}
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

#[cfg(windows)]
fn scanner() -> Result<Command, String> {
    use std::os::windows::process::CommandExt;
    // Defender ships a fallback executable and a copy in each platform update.
    let mut paths = Vec::new();
    if let Some(root) = std::env::var_os("ProgramData") {
        let dir = PathBuf::from(root).join(r"Microsoft\Windows Defender\Platform");
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            paths.push(entry.path().join("MpCmdRun.exe"));
        }
        paths.sort_by_key(|p| std::cmp::Reverse(p.metadata().ok().and_then(|m| m.modified().ok())));
    }
    if let Some(root) = std::env::var_os("ProgramFiles") {
        paths.push(PathBuf::from(root).join(r"Windows Defender\MpCmdRun.exe"));
    }
    let exe = paths
        .into_iter()
        .find(|p| p.is_absolute() && p.is_file())
        .ok_or("Microsoft Defender is unavailable")?;
    let mut cmd = Command::new(&exe);
    cmd.current_dir(exe.parent().unwrap())
        .creation_flags(0x08000000)
        .args(["-Scan", "-ScanType", "3", "-DisableRemediation", "-File"]);
    Ok(cmd)
}
#[cfg(not(windows))]
fn scanner() -> Result<Command, String> {
    let exe = ["/usr/bin/clamscan", "/usr/local/bin/clamscan"]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .ok_or("Install ClamAV and its definitions to scan files")?;
    Ok(clamscan(&exe))
}
#[cfg(not(windows))]
fn clamscan(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.current_dir("/").args([
        "--no-summary",
        "--alert-exceeds-max=yes",
        "--max-filesize=2047M",
        "--max-scansize=2047M",
    ]);
    cmd
}

fn stop_scan(child: &mut std::process::Child, cancel: &AtomicBool) -> String {
    let _ = child.kill();
    let _ = child.wait();
    if cancel.load(Ordering::Relaxed) {
        "Scan cancelled"
    } else {
        "Antivirus scan timed out"
    }
    .into()
}

fn run(mut cmd: Command, cancel: &AtomicBool, limit: Duration) -> Result<(), String> {
    let mut child = cmd
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Cannot start the scanner: {e}"))?;
    let start = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) || start.elapsed() >= limit {
            return Err(stop_scan(&mut child, cancel));
        }
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(_)) => {
                return Err(
                    "Antivirus detected a threat or could not finish the scan. Playback blocked."
                        .into(),
                );
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

pub fn checked_file(path: &Path, cancel: &AtomicBool) -> Result<File, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Open cancelled".into());
    }
    if !enabled() {
        return bear_player::system::open(path).map_err(|e| e.to_string());
    }
    scan_file(path, cancel, scanner)
}

#[cfg(windows)]
fn hold_target(path: &Path) -> Result<File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
    // Defender takes a path. Keep the target open without write or
    // delete sharing through both the scan and the worker's lifetime.
    if !path.is_file() {
        return Err("This is not an ordinary file".into());
    }
    File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(|e| format!("Cannot hold this file read-only for scanning: {e}"))
}
fn check_scan_target(path: &Path, before: &std::fs::Metadata) -> Result<(), String> {
    let after = path.metadata().map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (
            before.dev(),
            before.ino(),
            before.ctime(),
            before.ctime_nsec(),
        ) != (after.dev(), after.ino(), after.ctime(), after.ctime_nsec())
        {
            return Err("File changed during scan. Open it again.".into());
        }
    }
    if !after.is_file()
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
    {
        return Err("File changed during scan. Open it again.".into());
    }
    Ok(())
}
fn scan_command(mut cmd: Command, _file: &File, _path: &Path) -> Result<Command, String> {
    #[cfg(windows)]
    cmd.arg(_path).stdin(Stdio::null());
    #[cfg(not(windows))]
    {
        // clamscan accepts a single dash for stdin. Give it the same open
        // file as the worker, even if the original path changes.
        cmd.arg("-")
            .stdin(_file.try_clone().map_err(|e| e.to_string())?);
    }
    Ok(cmd)
}

#[cfg(not(windows))]
fn rewind_scanned(file: &mut File, expected: u64) -> Result<(), String> {
    use std::io::Seek;
    // Duplicated descriptors share an offset. Reject a nominal success
    // if the scanner left input unread, then restore the original cursor.
    if file.stream_position().map_err(|e| e.to_string())? != expected {
        return Err("Antivirus did not read the entire file. Playback blocked.".into());
    }
    file.rewind().map_err(|e| e.to_string())?;
    Ok(())
}
fn scan_file(
    path: &Path,
    cancel: &AtomicBool,
    scanner: impl FnOnce() -> Result<Command, String>,
) -> Result<File, String> {
    #[cfg(windows)]
    let path_buf = path.canonicalize().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let path = path_buf.as_path();
    #[cfg(windows)]
    let file = hold_target(path)?;
    #[cfg(not(windows))]
    let mut file = bear_player::system::open(path).map_err(|e| e.to_string())?;

    let before = file.metadata().map_err(|e| e.to_string())?;
    if !before.is_file() {
        return Err("This is not an ordinary file".into());
    }
    #[cfg(not(windows))]
    if before.len() > 2047 << 20 {
        return Err("File exceeds the ClamAV scan limit. Playback blocked.".into());
    }
    let cmd = scan_command(scanner()?, &file, path)?;
    run(cmd, cancel, Duration::from_secs(180))?;
    #[cfg(not(windows))]
    rewind_scanned(&mut file, before.len())?;
    check_scan_target(path, &before)?;
    Ok(file)
}

#[cfg(all(test, windows))]
#[test]
fn defender_target_is_read_only_until_scan_completes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example file.mp4");
    std::fs::write(&path, b"test content").unwrap();
    let result = scan_file(&path, &AtomicBool::new(false), || {
        assert!(File::open(&path).is_ok());
        assert!(File::options().write(true).open(&path).is_err());
        assert!(std::fs::rename(&path, dir.path().join("other")).is_err());
        Err("No scanner".into())
    });
    assert_eq!(result.unwrap_err(), "No scanner");
    assert!(File::options().write(true).open(&path).is_ok());
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    // Use a local, test-only database. This test never needs a real
    // malicious file or changes to the machine's scanner configuration.
    #[test]
    #[ignore = "requires a local clamscan executable"]
    fn clamscan_checks_the_supplied_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("example file.wav");
        let database = dir.path().join("sample.ndb");
        let marker = b"Bear Player scanner functional test sample only";
        let hex: String = marker.iter().map(|b| format!("{b:02x}")).collect();
        std::fs::write(&database, format!("BearTest:0:*:{hex}\n")).unwrap();
        let stop = AtomicBool::new(false);
        let scan = || {
            scan_file(&path, &stop, || {
                let mut cmd = match std::env::var_os("BEAR_TEST_CLAMSCAN") {
                    Some(exe) => clamscan(Path::new(&exe)),
                    None => scanner()?,
                };
                cmd.arg("--database").arg(&database);
                Ok(cmd)
            })
        };
        let mut audio = b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\
            \x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x04\0\0\0\0\x40\0\xc0"
            .to_vec();
        std::fs::write(&path, &audio).unwrap();
        scan().unwrap();
        audio.extend_from_slice(marker);
        std::fs::write(&path, &audio).unwrap();
        assert!(scan().unwrap_err().contains("Playback blocked"));
        assert_eq!(std::fs::read(&path).unwrap(), audio);
    }
    #[test]
    fn only_successful_scans_are_accepted() {
        use std::io::Read;
        let stop = AtomicBool::new(false);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("example file.mp4");
        std::fs::write(&path, b"test content").unwrap();
        let scan = |program: &str| scan_file(&path, &stop, || Ok(Command::new(program)));
        let mut file = scan("/bin/cat").unwrap();
        let mut content = String::new();
        file.read_to_string(&mut content).unwrap();
        assert_eq!(content, "test content");
        // A success code with unread input must not clear a file.
        assert!(scan("/bin/true").unwrap_err().contains("entire file"));
        for program in ["/bin/false", "/missing/scan"] {
            assert!(scan(program).is_err());
        }
        let replaced = scan_file(&path, &stop, || {
            std::fs::rename(&path, dir.path().join("original")).unwrap();
            std::fs::write(&path, b"test content").unwrap();
            Ok(Command::new(Path::new("/bin/cat")))
        });
        assert!(replaced.unwrap_err().contains("changed during scan"));
    }
    #[test]
    fn stalled_or_cancelled_scans_are_terminated() {
        let stop = AtomicBool::new(false);
        let sleep = || {
            let mut cmd = Command::new(Path::new("/bin/sleep"));
            cmd.arg("5").stdin(Stdio::null());
            cmd
        };
        assert!(
            run(sleep(), &stop, Duration::ZERO)
                .unwrap_err()
                .contains("timed out")
        );
        stop.store(true, Ordering::Relaxed);
        assert!(
            run(sleep(), &stop, Duration::from_secs(2))
                .unwrap_err()
                .contains("cancelled")
        );
    }
}
