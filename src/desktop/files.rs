use super::*;
use std::{io::Write, path::Path, process::Command};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    Open,
    Add,
    Folder,
    Save,
    Subtitle,
    Playlist,
}

pub fn choose(d: Dialog) -> Result<Vec<PathBuf>, String> {
    let many = matches!(d, Dialog::Open | Dialog::Add);
    #[cfg(target_os = "windows")]
    let output = {
        use std::os::windows::process::CommandExt;
        let spec = match d {
            Dialog::Folder => "$d=New-Object System.Windows.Forms.FolderBrowserDialog",
            Dialog::Save => {
                "$d=New-Object System.Windows.Forms.SaveFileDialog; $d.Filter='M3U8|*.m3u8|M3U|*.m3u|PLS|*.pls'; $d.DefaultExt='m3u8'"
            }
            Dialog::Playlist => {
                "$d=New-Object System.Windows.Forms.OpenFileDialog; $d.Filter='Playlists|*.m3u;*.m3u8;*.pls'"
            }
            Dialog::Subtitle => {
                "$d=New-Object System.Windows.Forms.OpenFileDialog; $d.Filter='Captions|*.srt;*.vtt;*.ssa;*.ass;*.idx;*.sup;*.sub'"
            }
            _ => "$d=New-Object System.Windows.Forms.OpenFileDialog; $d.Multiselect=$true",
        };
        let field = if d == Dialog::Folder {
            "SelectedPath"
        } else if many {
            "FileNames"
        } else {
            "FileName"
        };
        let script = format!(
            "$ErrorActionPreference='Stop';[Console]::OutputEncoding=[System.Text.UTF8Encoding]::new($false);Add-Type -AssemblyName System.Windows.Forms;{spec};if($d.ShowDialog() -eq 'OK'){{$d.{field}}}"
        );
        Command::new("powershell.exe")
            .creation_flags(0x08000000)
            .args(["-NoProfile", "-STA", "-Command", &script])
            .output()
    };
    #[cfg(not(target_os = "windows"))]
    let output = {
        let mut z = Command::new("zenity");
        z.arg("--file-selection");
        if many {
            z.args(["--multiple", "--separator=\n"]);
        }
        match d {
            Dialog::Folder => {
                z.arg("--directory");
            }
            Dialog::Save => {
                z.args(["--save", "--confirm-overwrite", "--filename=Playlist.m3u8"]);
            }
            Dialog::Playlist => {
                z.arg("--file-filter=Playlists | *.m3u *.m3u8 *.pls");
            }
            Dialog::Subtitle => {
                z.arg("--file-filter=Subtitles | *.srt *.vtt *.ssa *.ass *.sup *.idx *.sub");
            }
            _ => (),
        }
        z.output().or_else(|_| {
            let mut k = Command::new("kdialog");
            k.arg(match d {
                Dialog::Folder => "--getexistingdirectory",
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
    };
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
        .filter(|p| {
            p.is_file()
                && matches!(
                    extension(p).as_str(),
                    "ac3"
                        | "eac3"
                        | "asf"
                        | "wmv"
                        | "wma"
                        | "ec3"
                        | "mp2"
                        | "mp3"
                        | "mp4"
                        | "mov"
                        | "m4a"
                        | "mkv"
                        | "ts"
                        | "mpg"
                        | "mpeg"
                        | "vob"
                        | "ivf"
                        | "m1v"
                        | "m2v"
                        | "m2ts"
                        | "mts"
                        | "mka"
                        | "webm"
                        | "avi"
                        | "wav"
                        | "aiff"
                        | "aif"
                        | "aac"
                        | "flac"
                        | "ogg"
                        | "opus"
                        | "oga"
                        | "au"
                        | "h264"
                        | "h265"
                        | "265"
                        | "hevc"
                        | "264"
                        | "avc"
                        | "y4m"
                        | "png"
                        | "jpg"
                        | "jpeg"
                        | "bmp"
                        | "gif"
                        | "rf64"
                        | "bw64"
                )
        })
        .collect::<Vec<_>>();
    paths.sort_by_cached_key(|p| p.to_string_lossy().to_lowercase());
    Ok(paths)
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
        let full = if bear_player::network::remote(p) {
            p.clone()
        } else {
            std::path::absolute(p).map_err(|e| e.to_string())?
        };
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
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut f = fs::File::create_new(&tmp)?;
    let result = (|| {
        f.write_all(s.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
#[derive(Default)]
pub struct History {
    pub recent: Vec<(PathBuf, f64)>,
    pub(super) accent: Option<usize>,
    pub(super) skin: Skin,
    pub file: Option<PathBuf>,
}
impl History {
    pub fn read(portable: bool) -> Self {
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
        let file = folder.map(|p| p.join("bear-player").join("history.txt"));
        let mut h = Self {
            file,
            ..Self::default()
        };
        if let Some(s) = h.file.as_ref().and_then(|p| fs::read_to_string(p).ok()) {
            h.restore(&s);
        }
        h
    }
    fn restore(&mut self, s: &str) {
        let mut lines = s.lines();
        self.accent = lines
            .next()
            .and_then(|x| x.parse::<usize>().ok())
            .filter(|&i| i < COLORS.len());
        for line in lines.take(21) {
            if let Some(name) = line.strip_prefix("skin=") {
                self.skin = Skin::ALL
                    .iter()
                    .copied()
                    .find(|v| v.name() == name)
                    .unwrap_or_default();
            } else if self.recent.len() < 20
                && let Some((n, p)) = line.split_once('\t')
                && let Ok(t) = n.parse::<f64>()
                && t.is_finite()
                && t >= 0.
            {
                self.recent.push((p.into(), t));
            }
        }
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
    pub fn write(&self) -> std::io::Result<()> {
        let Some(path) = &self.file else {
            return Ok(());
        };
        fs::create_dir_all(path.parent().unwrap())?;
        let mut s = format!("{}\n", self.accent.unwrap_or(COLORS.len()));
        for (p, t) in &self.recent {
            s.push_str(&format!("{t}\t{}\n", p.display()))
        }
        s.push_str(&format!("skin={}\n", self.skin.name()));
        atomic(path, &s)
    }
}

#[test]
fn skin_preferences() {
    let mut h = History::default();
    h.restore("2\n12.5\tmovie.mkv\n");
    assert_eq!(h.skin, Skin::Northern);
    assert_eq!(h.accent, Some(2));
    assert_eq!(h.recent[0].1, 12.5);
    let mut unknown = History::default();
    unknown.restore("bad\nskin=unknown\n");
    assert_eq!(unknown.skin, Skin::Northern);
    assert_eq!(unknown.accent, None);
    let path = std::env::temp_dir().join(format!("bear-skins-{}.txt", std::process::id()));
    for &skin in Skin::ALL {
        let mut h = History {
            file: Some(path.clone()),
            skin,
            ..Default::default()
        };
        for i in 0..20 {
            h.record(Path::new(&format!("{i}.wav")), i as f64)
        }
        h.write().unwrap();
        let mut read = History::default();
        read.restore(&fs::read_to_string(&path).unwrap());
        assert_eq!(read.skin, skin);
        assert_eq!(read.accent, None);
        assert_eq!(read.recent, h.recent);
    }
    fs::remove_file(path).unwrap();
}
