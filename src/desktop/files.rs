//! Open file dialogs and persist settings, recent files and playlists.

use super::*;
#[cfg(not(windows))]
use std::process::Command;
use std::{io::Write, path::Path};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    Open,
    Add,
    Folder,
    AddFolder,
    Save,
    Subtitle,
    Playlist,
    /// A file that shows how to repair the current one.
    Healthy,
    /// A video to show beside the current one.
    Compare,
}

#[cfg(windows)]
fn native_dialog(d: Dialog, many: bool) -> std::io::Result<std::process::Output> {
    let spec = match d {
        Dialog::Folder | Dialog::AddFolder => {
            "$d=New-Object System.Windows.Forms.FolderBrowserDialog"
        }
        Dialog::Save => {
            "$d=New-Object System.Windows.Forms.SaveFileDialog; \
                 $d.Filter='M3U8|*.m3u8|M3U|*.m3u|PLS|*.pls'; \
                 $d.DefaultExt='m3u8'"
        }
        Dialog::Playlist => {
            "$d=New-Object System.Windows.Forms.OpenFileDialog; \
                 $d.Filter='Playlists|*.m3u;*.m3u8;*.pls'"
        }
        Dialog::Healthy => {
            "$d=New-Object System.Windows.Forms.OpenFileDialog; \
                 $d.Title='Choose a healthy file from the same camera or program'; \
                 $d.Filter='Movies|*.mp4;*.mov;*.m4v;*.m4a;*.3gp;*.mkv;*.webm;*.avi;*.flv'"
        }
        Dialog::Compare => {
            "$d=New-Object System.Windows.Forms.OpenFileDialog; \
                 $d.Title='Choose an image or video to compare'"
        }
        Dialog::Subtitle => {
            "$d=New-Object System.Windows.Forms.OpenFileDialog; \
                 $d.Filter='Captions|*.srt;*.vtt;*.ssa;*.ass;*.idx;*.sup;*.sub'"
        }
        _ => "$d=New-Object System.Windows.Forms.OpenFileDialog; $d.Multiselect=$true",
    };
    let field = if matches!(d, Dialog::Folder | Dialog::AddFolder) {
        "SelectedPath"
    } else if many {
        "FileNames"
    } else {
        "FileName"
    };
    let script = format!(
        "$ErrorActionPreference='Stop';\
             [Console]::OutputEncoding=[System.Text.UTF8Encoding]::new($false);\
             Add-Type -AssemblyName System.Windows.Forms;{spec};\
             if($d.ShowDialog() -eq 'OK'){{$d.{field}}}"
    );
    bear_player::system::program("powershell")
        .args(["-NoProfile", "-STA", "-Command", &script])
        .output()
}
#[cfg(not(windows))]
fn native_dialog(d: Dialog, many: bool) -> std::io::Result<std::process::Output> {
    let mut z = Command::new("zenity");
    z.arg("--file-selection");
    if many {
        z.args(["--multiple", "--separator=\n"]);
    }
    match d {
        Dialog::Folder | Dialog::AddFolder => {
            z.arg("--directory");
        }
        Dialog::Save => {
            z.args(["--save", "--confirm-overwrite", "--filename=Playlist.m3u8"]);
        }
        Dialog::Playlist => {
            z.arg("--file-filter=Playlists | *.m3u *.m3u8 *.pls");
        }
        Dialog::Healthy => {
            z.args([
                "--title=Choose a healthy file from the same camera or program",
                "--file-filter=Movies | *.mp4 *.mov *.m4v *.m4a *.3gp \
                     *.mkv *.webm *.avi *.flv *.MP4 *.MOV *.AVI",
            ]);
        }
        Dialog::Compare => {
            z.arg("--title=Choose an image or video to compare");
        }
        Dialog::Subtitle => {
            z.arg("--file-filter=Subtitles | *.srt *.vtt *.ssa *.ass *.sup *.idx *.sub");
        }
        _ => (),
    }
    z.output().or_else(|_| {
        let mut k = Command::new("kdialog");
        k.arg(match d {
            Dialog::Folder | Dialog::AddFolder => "--getexistingdirectory",
            Dialog::Save => "--getsavefilename",
            _ => "--getopenfilename",
        });
        if many {
            k.args(["--multiple", "--separate-output"]);
        }
        if d == Dialog::Save {
            k.arg("Playlist.m3u8");
        }
        k.output()
    })
}
/// Open a native picker, returning selected paths or an empty list on cancel.
/// Reports launch errors and invalid text from the external program.
pub fn choose(d: Dialog) -> Result<Vec<PathBuf>, String> {
    let many = matches!(d, Dialog::Open | Dialog::Add);
    let output = native_dialog(d, many);
    let out = output
        .map_err(|_| "File dialog unavailable. On Linux install zenity or kdialog.".to_owned())?;
    if !out.status.success() && !out.stderr.is_empty() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    Ok(String::from_utf8(out.stdout)
        .map_err(|_| "Expected UTF-8 filenames")?
        .lines()
        .filter(|x| !x.is_empty())
        .map(PathBuf::from)
        .collect())
}

pub fn folder(path: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = fs::read_dir(path)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|d| d.path())
        .filter(|p| p.is_file() && associations::media_extension(&extension(p)))
        .collect::<Vec<_>>();
    paths.sort_by_cached_key(|p| p.to_string_lossy().to_lowercase());
    Ok(paths)
}

/// Local files may be opened from another directory later. URLs must stay intact.
pub(super) fn saved_path(path: &Path) -> Result<PathBuf, String> {
    if bear_player::network::remote(path) {
        Ok(path.to_owned())
    } else {
        std::path::absolute(path).map_err(|e| e.to_string())
    }
}

pub fn save(path: &Path, paths: &[PathBuf]) -> Result<(), String> {
    let pls = extension(path) == "pls";
    if !pls && !matches!(extension(path).as_str(), "m3u" | "m3u8") {
        return Err("Use a .m3u8, .m3u or .pls filename".into());
    }
    let mut text = if pls {
        String::from("[playlist]\n")
    } else {
        String::from("#EXTM3U\n")
    };
    for (i, p) in paths.iter().enumerate() {
        let full = saved_path(p)?;
        let name = full.to_str().ok_or("Playlist paths must be UTF-8")?;
        if name.contains(['\n', '\r']) || full == path {
            return Err("Invalid playlist destination or path".into());
        }
        if pls {
            text.push_str(&format!("File{}=", i + 1))
        }
        text.push_str(name);
        text.push('\n')
    }
    if pls {
        text.push_str(&format!("NumberOfEntries={}\nVersion=2\n", paths.len()))
    }
    atomic(path, &text).map_err(|e| e.to_string())
}
pub(super) fn atomic(path: &Path, s: &str) -> std::io::Result<()> {
    replace(path, s, true)
}
/// Replace a file as a whole. If it has to last, wait until the disk has it.
fn replace(path: &Path, s: &str, last: bool) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut f = fs::File::create_new(&tmp)?;
    let result = (|| {
        f.write_all(s.as_bytes())?;
        if last {
            f.sync_all()?
        }
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
/// Settings, and the recently played files with their positions. The list is
/// only stored while the user wants it.
pub struct History {
    pub recent: Vec<(PathBuf, f64)>,
    pub(super) accent: Option<usize>,
    pub(super) look: Look,
    pub(super) keep: bool,
    /// Playback jumps over parts that are missing in the file.
    pub skip: bool,
    /// The graphics card may convert colours.
    pub card: bool,
    /// Size of the interface in percent, or as large as the desktop says.
    pub(super) size: Option<usize>,
    /// Channels of the sound, or none for as many as there are speakers.
    pub(super) channels: u8,
    /// A list from before it became optional still exists.
    pub(super) leftover: bool,
    pub file: Option<PathBuf>,
}
impl Default for History {
    fn default() -> Self {
        Self {
            recent: vec![],
            accent: None,
            look: Look::default(),
            keep: false,
            skip: true,
            card: true,
            size: None,
            channels: 0,
            leftover: false,
            file: None,
        }
    }
}
impl History {
    /// Read the settings. Also tells whether an earlier version, which always
    /// kept a list, has left one.
    pub fn read(portable: bool) -> (Self, bool) {
        let folder = std::env::var_os(if cfg!(windows) {
            "APPDATA"
        } else {
            "XDG_CONFIG_HOME"
        })
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")));
        let folder = if portable {
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(PathBuf::from))
        } else {
            folder
        };
        let mut h = Self {
            file: folder.map(|p| p.join("bear-player").join("history.txt")),
            ..Self::default()
        };
        let text = h.settings().and_then(|p| fs::read_to_string(p).ok());
        let old = text.is_none() && h.file.as_ref().is_some_and(|p| p.exists());
        h.restore(&text.unwrap_or_default());
        if h.keep {
            h.list()
        }
        h.leftover = !h.keep && h.file.as_ref().is_some_and(|p| p.exists());
        (h, old)
    }
    fn settings(&self) -> Option<PathBuf> {
        Some(self.file.as_ref()?.with_file_name("settings.txt"))
    }
    fn restore(&mut self, s: &str) {
        for (key, value) in s.lines().filter_map(|l| l.split_once('=')) {
            match (key.trim(), value.trim()) {
                ("look", v) => {
                    let look = Look::ALL.into_iter().find(|l| l.name() == v);
                    self.look = look.unwrap_or_default()
                }
                ("accent", v) => self.accent = v.parse().ok().filter(|&i: &usize| i < COLORS.len()),
                ("recent", v) => self.keep = v == "on",
                ("skip", v) => self.skip = v != "off",
                ("card", v) => self.card = v != "off",
                ("channels", v) => {
                    self.channels = v
                        .parse()
                        .ok()
                        .filter(|v| matches!(v, 1 | 2 | 6 | 8))
                        .unwrap_or(0)
                }
                ("size", v) => self.size = v.parse().ok().filter(|v| zoom::SIZES.contains(v)),
                _ => (),
            }
        }
    }
    /// Add the stored list behind what this session has played.
    fn list(&mut self) {
        let text = self.file.as_ref().and_then(|p| fs::read_to_string(p).ok());
        for line in text.unwrap_or_default().lines() {
            if let Some((n, p)) = line.split_once('\t')
                && let Ok(t) = n.parse::<f64>()
                && t.is_finite()
                && t >= 0.
                && !self.recent.iter().any(|r| r.0.as_path() == Path::new(p))
            {
                self.recent.push((p.into(), t));
            }
        }
        self.recent.truncate(20)
    }
    pub fn record(&mut self, path: &Path, t: f64) {
        let Ok(p) = std::path::absolute(path) else {
            return;
        };
        if p.to_string_lossy().contains(['\r', '\n']) {
            return;
        }
        self.recent.retain(|(old, _)| old != &p);
        self.recent.insert(0, (p, t));
        self.recent.truncate(20);
    }
    /// Store the list, if it is wanted.
    pub fn write(&self) -> std::io::Result<()> {
        self.put(true)
    }
    /// The same without waiting for the disk.
    pub fn write_soon(&self) -> std::io::Result<()> {
        self.put(false)
    }
    fn put(&self, last: bool) -> std::io::Result<()> {
        let Some(path) = self.file.as_ref().filter(|_| self.keep) else {
            return Ok(());
        };
        fs::create_dir_all(path.parent().unwrap())?;
        let list = self.recent.iter();
        let s: String = list
            .map(|(p, t)| format!("{t}\t{}\n", p.display()))
            .collect();
        replace(path, &s, last)
    }
    pub(super) fn save(&self) -> std::io::Result<()> {
        let Some(path) = self.settings() else {
            return Ok(());
        };
        fs::create_dir_all(path.parent().unwrap())?;
        let on = |v| if v { "on" } else { "off" };
        let mut s = format!(
            "look={}\nrecent={}\nskip={}\ncard={}\n",
            self.look.name(),
            on(self.keep),
            on(self.skip),
            on(self.card)
        );
        if let Some(i) = self.accent {
            s.push_str(&format!("accent={i}\n"))
        }
        if let Some(v) = self.size {
            s.push_str(&format!("size={v}\n"))
        }
        if self.channels != 0 {
            s.push_str(&format!("channels={}\n", self.channels))
        }
        atomic(&path, &s)
    }
    /// Turn the list on or off. Off also deletes what was stored.
    pub(super) fn remember(&mut self, on: bool) -> std::io::Result<()> {
        self.keep = on;
        if on {
            self.leftover = false;
            self.list()
        } else {
            self.forget()?
        }
        self.save()?;
        self.write()
    }
    pub(super) fn forget(&mut self) -> std::io::Result<()> {
        self.recent.clear();
        self.leftover = false;
        match self.file.as_ref().map(fs::remove_file) {
            Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[test]
fn preferences() {
    let dir = std::env::temp_dir().join(format!("bear-settings-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let file = dir.join("history.txt");
    let new = || History {
        file: Some(file.clone()),
        ..Default::default()
    };
    // Nothing about played files is stored unless asked for.
    let mut h = new();
    assert!(!h.keep && h.skip);
    h.record(Path::new("secret.mkv"), 5.);
    h.look = Look::Light;
    h.accent = Some(2);
    h.size = Some(150);
    h.channels = 6;
    h.write().unwrap();
    h.save().unwrap();
    assert!(!file.exists());
    let text = fs::read_to_string(dir.join("settings.txt")).unwrap();
    assert!(!text.contains("secret"));
    let mut read = new();
    read.restore(&text);
    assert!(read.look == Look::Light && read.accent == Some(2) && !read.keep);
    assert_eq!((read.size, read.channels), (Some(150), 6));
    // Turned on, the list survives and stays limited.
    h.remember(true).unwrap();
    for i in 0..30 {
        h.record(Path::new(&format!("{i}.wav")), i as f64)
    }
    h.write().unwrap();
    let mut read = new();
    read.restore(&fs::read_to_string(dir.join("settings.txt")).unwrap());
    assert!(read.keep);
    read.list();
    assert_eq!(read.recent.len(), 20);
    assert_eq!(read.recent[0].1, 29.);
    // Turned off, it is gone.
    read.remember(false).unwrap();
    assert!(!file.exists() && read.recent.is_empty());
    // Lists of earlier versions had a colour in front and a skin behind.
    fs::write(&file, "2\n12.5\tmovie.mkv\nskin=Swiss Modern\n").unwrap();
    let mut old = new();
    old.restore("look=unknown\naccent=99\nsize=7\nchannels=5\n");
    assert_eq!(old.channels, 0);
    assert!(old.look == Look::Dark && old.accent.is_none() && old.size.is_none());
    old.remember(true).unwrap();
    assert_eq!(old.recent, [(PathBuf::from("movie.mkv"), 12.5)]);
    fs::remove_dir_all(dir).unwrap()
}

#[test]
fn decoder_consent_is_never_saved_even_after_legacy_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History {
        file: Some(dir.path().join("history.txt")),
        ..History::default()
    };
    h.restore("card=on\ndecode=on\n");
    h.save().unwrap();
    let text = fs::read_to_string(h.settings().unwrap()).unwrap();
    assert!(text.contains("card=on"));
    assert!(!text.contains("decode="));
}
