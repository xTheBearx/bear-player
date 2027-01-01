//! Install local desktop entries and refresh requested MIME associations.
use super::*;

const LAUNCHER: &str = "bear-player-local.desktop";
const RAW: &[&str] = &[
    "eac3", "ec3", "rf64", "bw64", "ivf", "y4m", "dnxhd", "dnxhr", "dif", "h264", "264", "avc",
    "h265", "265", "hevc", "h266", "266", "vvc", "m1v", "m2v", "ifo",
];

pub(super) fn apply(exe: &Path, items: &[Format]) -> std::io::Result<String> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or_else(|| std::io::Error::other("Missing user data directory"))?;

    install_launcher(&home, exe)?;
    install_patterns(&home, items)?;
    set_defaults(items)
}

fn set_defaults(items: &[Format]) -> std::io::Result<String> {
    let mut failed = Vec::new();
    for mime in items.iter().flat_map(|v| v.mimes.split_whitespace()) {
        if !Command::new("gio")
            .args(["mime", mime, LAUNCHER])
            .output()?
            .status
            .success()
        {
            failed.push(mime)
        }
    }
    if !failed.is_empty() {
        return Err(std::io::Error::other(format!(
            "Could not set {}",
            failed.join(", ")
        )));
    }
    Ok(format!(
        "Bear Player is the default for {} selected file types",
        items.len()
    ))
}

fn install_launcher(home: &Path, exe: &Path) -> std::io::Result<()> {
    let apps = home.join("applications");
    fs::create_dir_all(&apps)?;
    let icons = home.join("icons/hicolor/256x256/apps");
    fs::create_dir_all(&icons)?;
    fs::write(icons.join("bear-player.png"), ICON)?;

    let escaped = escape_exe(exe)?;
    let types = FORMATS
        .iter()
        .flat_map(|v| v.2.split_whitespace())
        .collect::<Vec<_>>()
        .join(";");
    files::atomic(
        &apps.join(LAUNCHER),
        &format!(
            "[Desktop Entry]\nType=Application\nName=Bear Player\nNoDisplay=true\n\
             Icon=bear-player\nExec=\"{escaped}\" %F\nMimeType={types};\n"
        ),
    )
}

fn escape_exe(exe: &Path) -> std::io::Result<String> {
    let path = exe
        .to_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or_else(|| std::io::Error::other("Unsupported installation path"))?;
    let escaped = path
        .replace('\\', r"\\\\")
        .replace('"', r#"\\""#)
        .replace('$', r"\\$")
        .replace('`', r"\\`")
        .replace('%', "%%");
    Ok(escaped)
}

fn raw_patterns(item: &Format) -> String {
    let mut globs = String::new();
    for ext in item
        .extensions
        .split_whitespace()
        .filter(|e| RAW.contains(e))
    {
        globs.push_str(&format!(r#"<glob pattern="*.{ext}" weight="40"/>"#));
    }

    globs
}

fn write_patterns(home: &Path, item: &Format, globs: &str) -> std::io::Result<()> {
    let dir = home.join("mime/packages");
    fs::create_dir_all(&dir)?;
    let xml = format!(
        concat!(
            r#"<?xml version="1.0"?>"#,
            r#"<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">"#,
            r#"<mime-type type="{}">{}</mime-type></mime-info>"#,
        ),
        item.mimes, globs
    );
    files::atomic(
        &dir.join(format!("bear-player-{}.xml", item.mimes.replace('/', "-"))),
        &xml,
    )
}

fn install_patterns(home: &Path, items: &[Format]) -> std::io::Result<()> {
    // Supply missing raw-stream filename patterns only for requested formats.
    let mut refresh = false;
    for item in items {
        let globs = raw_patterns(item);
        if !globs.is_empty() {
            write_patterns(home, item, &globs)?;
            refresh = true;
        }
    }
    if refresh
        && !Command::new("update-mime-database")
            .arg(home.join("mime"))
            .output()?
            .status
            .success()
    {
        return Err(std::io::Error::other(
            "Could not update the user MIME database",
        ));
    }

    Ok(())
}

#[test]
fn command_escapes_executable_paths_and_rejects_newlines() {
    let path = Path::new("/home/50%/$USER/Player");
    assert_eq!(escape_exe(path).unwrap(), r"/home/50%%/\\$USER/Player");
    assert!(escape_exe(Path::new("bad\nExec=value")).is_err());
}

#[test]
fn patterns_only_cover_missing_raw_stream_extensions() {
    let item = TYPES
        .iter()
        .find(|item| item.mimes == "video/mpeg")
        .unwrap();
    assert_eq!(
        raw_patterns(item),
        concat!(
            r#"<glob pattern="*.m1v" weight="40"/>"#,
            r#"<glob pattern="*.m2v" weight="40"/>"#
        )
    );
}
