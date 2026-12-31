// Keep folder ingestion and the default-app picker on one extension list.
// A Linux desktop associates a MIME type, Windows associates an extension.
#[cfg(target_os = "linux")]
use super::*;
use std::{
    path::Path,
    process::Command,
    sync::{LazyLock, mpsc},
};

pub(super) const GROUPS: [&str; 4] = ["Audio", "Video", "Images", "Playlists"];
#[derive(Clone, Copy)]
pub(super) struct Format {
    pub group: usize,
    pub extensions: &'static str,
    #[cfg(any(test, target_os = "linux"))]
    mimes: &'static str,
}
const FORMATS: &[(usize, &str, &str)] = &[
    (0, "aac", "audio/aac"),
    (0, "ac3", "audio/ac3"),
    (0, "aif aiff", "audio/x-aiff"),
    (0, "au", "audio/basic"),
    (0, "bw64", "audio/x-bw64"),
    (0, "dts dtshd", "audio/vnd.dts audio/vnd.dts.hd"),
    (0, "eac3 ec3", "audio/eac3"),
    (0, "flac", "audio/flac"),
    (0, "m4a", "audio/mp4"),
    (0, "mka", "audio/x-matroska"),
    (0, "mp2", "audio/mp2"),
    (0, "mp3", "audio/mpeg"),
    (
        0,
        "ogg oga",
        "audio/ogg audio/x-vorbis+ogg audio/x-flac+ogg",
    ),
    (0, "opus", "audio/x-opus+ogg"),
    (0, "rf64", "audio/x-rf64"),
    (0, "wav", "audio/vnd.wave"),
    (0, "wma", "audio/x-ms-wma"),
    (1, "3gp", "video/3gpp"),
    (1, "3g2", "video/3gpp2"),
    (1, "asf", "application/vnd.ms-asf"),
    (1, "avi divx", "video/vnd.avi"),
    (1, "flv", "video/x-flv"),
    (1, "h263 263", "video/h263"),
    (1, "dnxhd dnxhr", "video/x-dnxhd"),
    (1, "dv dif", "video/x-dv"),
    (1, "h264 264 avc", "video/x-h264"),
    (1, "h265 265 hevc", "video/x-h265"),
    (1, "h266 266 vvc", "video/x-h266"),
    (1, "ifo", "application/x-dvd-ifo"),
    (1, "ivf", "video/x-ivf"),
    (1, "m1v m2v mpg mpeg vob", "video/mpeg"),
    (1, "mkv", "video/x-matroska"),
    (1, "mov", "video/quicktime"),
    (1, "ogv ogm", "video/ogg video/x-ogm+ogg"),
    (1, "mp4 m4v", "video/mp4"),
    (1, "mxf", "application/mxf"),
    (1, "ts mts m2ts", "video/mp2t"),
    (1, "webm", "video/webm"),
    (1, "wmv", "video/x-ms-wmv"),
    (1, "y4m", "video/x-yuv4mpeg"),
    (2, "bmp", "image/bmp"),
    (2, "gif", "image/gif"),
    (2, "jpg jpeg", "image/jpeg"),
    (2, "png", "image/png"),
    (2, "webp", "image/webp"),
    (2, "heic", "image/heic"),
    (2, "heif", "image/heif"),
    (2, "heics", "image/heic-sequence"),
    (2, "heifs", "image/heif-sequence"),
    (2, "avif avifs", "image/avif image/avif-sequence"),
    (2, "apng", "image/apng"),
    (2, "tif tiff", "image/tiff"),
    (2, "jxl", "image/jxl"),
    (2, "ico", "image/vnd.microsoft.icon image/x-icon"),
    (2, "tga", "image/x-tga"),
    (
        3,
        "m3u m3u8",
        "audio/x-mpegurl application/vnd.apple.mpegurl",
    ),
    (3, "pls", "audio/x-scpls"),
];
fn choices(windows: bool) -> Vec<Format> {
    let mut result = Vec::new();
    for &(group, extensions, _mimes) in FORMATS {
        let item = Format {
            group,
            extensions,
            #[cfg(any(test, target_os = "linux"))]
            mimes: _mimes,
        };
        if windows {
            result.extend(extensions.split_whitespace().map(|ext| Format {
                extensions: ext,
                ..item
            }));
        } else {
            result.push(item)
        }
    }
    result
}
pub(super) static TYPES: LazyLock<Vec<Format>> = LazyLock::new(|| choices(cfg!(windows)));
pub(super) fn media_extension(ext: &str) -> bool {
    ext != "ifo"
        && FORMATS
            .iter()
            .any(|&(group, names, _)| group != 3 && names.split_whitespace().any(|v| v == ext))
}
pub(super) fn image_extension(ext: &str) -> bool {
    let matches = |names: &str| names.split_whitespace().any(|v| v == ext);
    FORMATS
        .iter()
        .any(|&(group, names, _)| group == 2 && matches(names))
}
#[derive(Default)]
pub(super) struct Picker {
    pub group: usize,
    pub selected: std::collections::BTreeSet<usize>,
    job: Option<mpsc::Receiver<Result<String, String>>>,
}
impl Picker {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub fn apply(&mut self) -> String {
        if self.busy() {
            return "Updating default apps…".into();
        }
        let items: Vec<_> = self
            .selected
            .iter()
            .filter_map(|&i| TYPES.get(i).copied())
            .collect();
        if items.is_empty() {
            return "Select at least one file type".into();
        }
        let (tx, rx) = mpsc::channel();
        if let Err(e) = std::thread::Builder::new().spawn(move || {
            let result = std::env::current_exe().and_then(|exe| apply(&exe, &items));
            let _ = tx.send(result.map_err(|e| format!("Default apps · {e}")));
        }) {
            return e.to_string();
        }
        self.job = Some(rx);
        "Updating default apps…".into()
    }
    pub fn poll(&mut self) -> Option<Result<String, String>> {
        let result = match self.job.as_ref()?.try_recv() {
            Ok(s) => s,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(_) => Err("Default app registration stopped".into()),
        };
        self.job = None;
        Some(result)
    }
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::apply;

#[cfg(any(windows, test))]
const REGISTER: &str = r#"
$ErrorActionPreference='Stop'
$root=[Microsoft.Win32.Registry]::CurrentUser
$path='Software\BearPlayer\Capabilities'
$caps=$root.CreateSubKey($path)
$caps.SetValue('ApplicationName','Bear Player')
$caps.SetValue('ApplicationDescription','Play local video, audio, images and playlists')
$caps.SetValue('ApplicationIcon','"'+$env:BEAR_EXE+'",0')
$files=$caps.CreateSubKey('FileAssociations')
foreach($ext in $env:BEAR_TYPES.Split(' ')){
    $id='BearPlayer.'+$ext
    $class=$root.CreateSubKey('Software\Classes\'+$id)
    $class.SetValue('','Bear Player '+$ext.ToUpperInvariant())
    $class.CreateSubKey('shell\open\command').SetValue('','"'+$env:BEAR_EXE+'" "%1"')
    $files.SetValue('.'+$ext,$id)
}
$root.CreateSubKey('Software\RegisteredApplications').SetValue('Bear Player',$path)
Start-Process 'ms-settings:defaultapps?registeredAppUser=Bear%20Player'
"#;

#[cfg(any(windows, test))]
fn windows_command(exe: &Path, items: &[Format]) -> Command {
    // Never interpolate the installation path into PowerShell source.
    let mut command = bear_player::system::program("powershell");
    command
        .env("BEAR_EXE", exe)
        .env(
            "BEAR_TYPES",
            items
                .iter()
                .map(|v| v.extensions)
                .collect::<Vec<_>>()
                .join(" "),
        )
        .args(["-NoProfile", "-NonInteractive", "-Command", REGISTER]);
    command
}
#[cfg(windows)]
fn apply(exe: &Path, items: &[Format]) -> std::io::Result<String> {
    let output = windows_command(exe, items).output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(
            String::from_utf8_lossy(&output.stderr).to_string(),
        ));
    }
    Ok("In Windows Default apps, choose Bear Player for each requested extension.".into())
}

#[cfg(not(any(target_os = "linux", windows)))]
fn apply(_: &Path, _: &[Format]) -> std::io::Result<String> {
    Err(std::io::Error::other(
        "Use your system default apps settings",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn photo_associations_and_queue_filter_agree() {
        use super::super::library::category;
        let names = "WEBP HEIC HEIF heics heifs avif avifs png apng \
                     tif tiff jxl ico tga gif jpg bmp";
        for ext in names.split_whitespace() {
            let name = format!("file.{ext}");
            assert!(media_extension(&ext.to_lowercase()));
            assert_eq!(category(Path::new(&name)), 3, "{name}");
        }
        assert_eq!(category(Path::new("film.mp4")), 2);
    }

    #[test]
    fn distinct_extensions_and_mime_aliases() {
        let windows = choices(true);
        let linux = choices(false);
        let mut ext = std::collections::HashSet::new();
        let mut mimes = std::collections::HashSet::new();
        for f in windows.iter() {
            assert!(ext.insert(f.extensions));
            assert!(f.extensions.chars().all(|c| c.is_ascii_alphanumeric()));
            assert_eq!(
                media_extension(f.extensions),
                f.group != 3 && f.extensions != "ifo"
            );
        }
        for f in linux {
            assert!(f.mimes.split_whitespace().all(|mime| mimes.insert(mime)));
        }
        for group in 0..GROUPS.len() {
            assert!(windows.iter().filter(|v| v.group == group).count() <= 48);
        }
    }

    #[test]
    fn windows_command_sets_only_selected_extensions() {
        let windows = choices(true);
        let selected: Vec<_> = windows
            .into_iter()
            .filter(|f| matches!(f.extensions, "mp3" | "jpeg"))
            .collect();
        let exe = Path::new(r"C:\Music & Videos\Bear Player.exe");
        let cmd = windows_command(exe, &selected);
        assert!(
            cmd.get_envs()
                .any(|(key, val)| key == "BEAR_TYPES" && val == Some("mp3 jpeg".as_ref()))
        );
        let script = cmd.get_args().last().unwrap().to_str().unwrap();
        assert!(script.contains("registeredAppUser=Bear%20Player"));
        assert!(script.contains(r#""%1""#));
        assert!(!script.contains("UserChoice"));
        assert!(!script.contains(exe.to_str().unwrap()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn isolated_linux_defaults() {
        let dir = std::env::temp_dir().join(format!("bear-defaults-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "desktop::associations::tests::linux_child",
                "--nocapture",
            ])
            .env_clear()
            .env("HOME", &dir)
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .env("XDG_DATA_HOME", dir.join("data"))
            .env("PATH", "/usr/bin:/bin")
            .env("BEAR_TEST_HOME", &dir)
            .env("LANG", "C")
            .output()
            .unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "runs only as isolated_linux_defaults child"]
    fn linux_child() {
        let root = PathBuf::from(std::env::var_os("BEAR_TEST_HOME").expect("isolated child only"));
        assert_eq!(
            std::env::var_os("XDG_DATA_HOME").unwrap(),
            root.join("data")
        );
        assert_eq!(
            std::env::var_os("XDG_CONFIG_HOME").unwrap(),
            root.join("config")
        );
        let exe = root.join("Bear Player");
        std::os::unix::fs::symlink("/bin/true", &exe).unwrap();
        fs::create_dir(root.join("config")).unwrap();
        let config = root.join("config/mimeapps.list");
        fs::write(
            &config,
            "[Default Applications]\nimage/png=existing.desktop;\n",
        )
        .unwrap();
        let formats: Vec<_> = TYPES
            .iter()
            .copied()
            .filter(|f| matches!(f.extensions, "mp3" | "y4m"))
            .collect();
        apply(&exe, &formats).unwrap();
        verify_linux_defaults(&root, &config);
    }

    #[cfg(target_os = "linux")]
    fn verify_linux_defaults(root: &Path, config: &Path) {
        let result = fs::read_to_string(config).unwrap();
        assert!(result.contains("image/png=existing.desktop"));
        for mime in ["audio/mpeg", "video/x-yuv4mpeg"] {
            assert!(
                result.contains(&format!("{mime}=bear-player-local.desktop")),
                "{result}"
            );
            let out = Command::new("gio").args(["mime", mime]).output().unwrap();
            assert!(
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .next()
                    .unwrap()
                    .contains("bear-player-local.desktop")
            );
        }
        assert!(!result.contains("video/mp4"));
        let desktop =
            fs::read_to_string(root.join("data/applications/bear-player-local.desktop")).unwrap();
        assert!(desktop.contains("Bear Player\" %F"));
    }
}
