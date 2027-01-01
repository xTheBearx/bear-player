//! What a file from a stranger must not reach: programs and libraries that
//! lie beside it, other computers, devices, and all of the memory.
use std::{fs::File, io::Read, path::Path, process::Command};
#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetDefaultDllDirectories(flags: u32) -> i32;
    fn SetDllDirectoryW(path: *const u16) -> i32;
    fn GetSystemDirectoryW(text: *mut u16, size: u32) -> u32;
}
/// Load libraries of Windows from its own folder only. Otherwise it also
/// looks beside the program and in the current folder, which is that of the
/// film if a film is opened in Explorer. Call this before anything else.
pub fn harden() {
    // SAFETY: documented functions, and the text ends with a zero.
    #[cfg(windows)]
    unsafe {
        SetDefaultDllDirectories(0x800);
        SetDllDirectoryW([0].as_ptr());
    }
}
/// The folder of the programs of Windows.
#[cfg(windows)]
fn folder() -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut text = [0; 512];
    // SAFETY: the function gets the size of the buffer.
    let n = unsafe { GetSystemDirectoryW(text.as_mut_ptr(), text.len() as u32) } as usize;
    let text = text.get(..n).filter(|t| !t.is_empty())?;
    Some(std::ffi::OsString::from_wide(text).into())
}
/// A program of the system. Windows would look for it beside this program
/// first, where a browser may have put another one of that name.
pub fn program(name: &str) -> Command {
    #[cfg(windows)]
    if let Some(folder) = folder() {
        let own = match name {
            "powershell" => folder.join(r"WindowsPowerShell\v1.0\powershell.exe"),
            _ => folder.join(name).with_extension("exe"),
        };
        let places = std::env::var_os("PATH").unwrap_or_default();
        let path = std::iter::once(own.clone())
            .chain(
                std::env::split_paths(&places)
                    .filter(|p| p.is_absolute())
                    .map(|p| p.join(name).with_extension("exe")),
            )
            .find(|p| p.is_file())
            .unwrap_or(own);
        let mut command = Command::new(path);
        // It looks for libraries in the current folder as well.
        command.current_dir(folder);
        use std::os::windows::process::CommandExt;
        // Without a window of its own.
        command.creation_flags(0x08000000);
        return command;
    }
    Command::new(name)
}
/// Whether Windows takes a name for one on another computer or for a device.
/// Merely looking at such a file sends the name and the hashed password of
/// the user to the other computer.
fn distant(name: &str) -> bool {
    let name = name.replace('/', "\\");
    if let Some(rest) = name
        .strip_prefix(r"\\?\")
        .or_else(|| name.strip_prefix(r"\??\"))
    {
        // Only a drive is near.
        return !matches!(rest.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic());
    }
    name.starts_with(r"\\")
}
/// Whether an entry of a playlist needs the consent of the user, because it
/// leads to another computer than the playlist itself.
pub fn needs_consent(entry: &Path, playlist: &Path) -> bool {
    let host = |p: &Path| {
        let p = p.to_string_lossy().replace('/', "\\").to_lowercase();
        let host = p.strip_prefix(r"\\")?.split('\\').next()?.to_owned();
        (!matches!(host.as_str(), "" | "." | "?")).then_some(host)
    };
    cfg!(windows)
        && distant(&entry.to_string_lossy())
        && (host(entry).is_none() || host(entry) != host(playlist))
}
/// An ordinary file. Pipes and devices may never answer or never end.
pub fn open(path: &Path) -> std::io::Result<File> {
    if !path.metadata()?.is_file() {
        return Err(std::io::Error::other("This is not an ordinary file"));
    }
    File::open(path)
}
/// The text of a file that is not longer than it should be.
pub fn read_text(path: &Path, limit: u64) -> Result<String, String> {
    let mut data = vec![];
    open(path)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut data))
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > limit {
        return Err("The file is too large for a text".into());
    }
    String::from_utf8(data).map_err(|_| "The file is not a text in UTF-8".into())
}
#[test]
fn names_on_other_computers() {
    for name in [
        r"\\host\share\a.mkv",
        "//host/share/a.mkv",
        r"/\host\a",
        r"\\?\UNC\host\share\a",
        r"\??\UNC\host\a",
        r"\\.\pipe\a",
        r"\\?\GLOBALROOT\Device\Mup\host\a",
    ] {
        assert!(distant(name), "{name}")
    }
    for name in [r"C:\a.mkv", r"a\b.mkv", "../a.mkv", r"\\?\C:\a.mkv", "/a/b"] {
        assert!(!distant(name), "{name}")
    }
    let entry = Path::new(r"\\host\share\a.mkv");
    let near = needs_consent(entry, Path::new(r"\\HOST\share\list.m3u"));
    let far = needs_consent(entry, Path::new(r"C:\list.m3u"));
    assert_eq!((near, far), (false, cfg!(windows)));
}
#[test]
fn texts_have_a_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.srt");
    std::fs::write(&path, "12345").unwrap();
    assert_eq!(read_text(&path, 5).unwrap(), "12345");
    assert!(read_text(&path, 4).is_err());
    assert!(read_text(dir.path(), 4).is_err());
    #[cfg(unix)]
    assert!(read_text(Path::new("/dev/zero"), 4).is_err())
}
/// Windows looks for a bare name beside the player first, where a download
/// may lie. Programs that exist on Windows have to go through `program`.
#[test]
fn programs_have_a_place() {
    fn look(folder: &Path, wrong: &mut Vec<String>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                look(&path, wrong);
                continue;
            }
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for rest in text.split(concat!("Command::", "new(\"")).skip(1) {
                let name = rest.split('"').next().unwrap();
                // These are for Linux.
                if !["gio", "kdialog", "update-mime-database", "zenity"].contains(&name) {
                    wrong.push(format!("{name} in {}", path.display()))
                }
            }
        }
    }
    let mut wrong = vec![];
    look(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut wrong,
    );
    assert!(wrong.is_empty(), "{wrong:?}");
}
/// A decoder process has just one pre-opened, read-only media file. All
/// readers (including the independent metadata reader) use positional I/O.
/// Duplicating a handle alone would leave them sharing the same seek offset.
static INPUT: std::sync::OnceLock<(std::path::PathBuf, File)> = std::sync::OnceLock::new();

#[doc(hidden)]
pub fn set_decoder_input(path: std::path::PathBuf, file: File) -> std::io::Result<()> {
    INPUT
        .set((path, file))
        .map_err(|_| std::io::Error::other("Decoder already initialized"))
}

/// Read-only media handle with an independent logical cursor. In a decoder with
/// a configured input, access is restricted to that input.
pub struct MediaFile {
    file: File,
    cursor: u64,
}
impl MediaFile {
    /// Start at byte zero. Clone the configured decoder handle for its matching
    /// path or open the path normally when no input is configured. Other paths
    /// in a restricted decoder return permission denied.
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let file = match INPUT.get() {
            Some((allowed, file)) if allowed == path => file.try_clone()?,
            Some(_) => return Err(std::io::ErrorKind::PermissionDenied.into()),
            None => File::open(path)?,
        };
        Ok(Self { file, cursor: 0 })
    }
    /// Query metadata on the open handle, propagating file system errors.
    pub fn metadata(&self) -> std::io::Result<std::fs::Metadata> {
        self.file.metadata()
    }
}
impl Read for MediaFile {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        #[cfg(unix)]
        let count = std::os::unix::fs::FileExt::read_at(&self.file, bytes, self.cursor)?;
        #[cfg(windows)]
        let count = std::os::windows::fs::FileExt::seek_read(&self.file, bytes, self.cursor)?;
        self.cursor += count as u64;
        Ok(count)
    }
}
impl std::io::Seek for MediaFile {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        use std::io::SeekFrom::*;
        let pos = match to {
            Start(at) => Some(at),
            Current(by) => self.cursor.checked_add_signed(by),
            End(by) => self.metadata()?.len().checked_add_signed(by),
        }
        .filter(|n| *n <= i64::MAX as u64)
        .ok_or(std::io::ErrorKind::InvalidInput)?;
        self.cursor = pos;
        Ok(pos)
    }
}
#[test]
fn independent_media_positions() {
    use std::io::{Seek, SeekFrom};
    let f = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(f.path(), b"sample").unwrap();
    let mut a = MediaFile::open(f.path()).unwrap();
    let mut b = MediaFile {
        file: a.file.try_clone().unwrap(),
        cursor: 0,
    };
    let mut data = [0; 2];
    a.seek(SeekFrom::End(-2)).unwrap();
    b.read_exact(&mut data).unwrap();
    assert_eq!(&data, b"sa");
    a.read_exact(&mut data).unwrap();
    assert_eq!(&data, b"le");
    assert!(a.seek(SeekFrom::Current(-7)).is_err());
}
