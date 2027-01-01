//! Treat an unrecognised or relocated binary as a standalone copy.
use super::{
    config::{CURRENT, REPO, Result},
    transfer::{Event, Worker},
};
use std::path::Path;
use std::process::{Command, Stdio};

pub(super) fn managed() -> bool {
    let portable = std::env::args_os().any(|s| s == "--portable");
    allow_installer(portable, || {
        std::env::current_exe().is_ok_and(|p| installed(&p))
    })
}

fn allow_installer(portable: bool, known: impl FnOnce() -> bool) -> bool {
    !portable && known()
}

fn output(command: &mut Command) -> Option<String> {
    let response = command.stderr(Stdio::null()).output().ok()?;
    if !response.status.success() {
        return None;
    }
    String::from_utf8(response.stdout).ok()
}

#[cfg(windows)]
fn installed(exe: &Path) -> bool {
    // Inno uses this per-user key, even for a custom installation folder.
    let script = concat!(
        "$ErrorActionPreference='Stop';",
        "[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);",
        "$path='HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion",
        "\\Uninstall\\BearPlayer.xTheBearx_is1';",
        "$app=Get-ItemProperty -LiteralPath $path;",
        "[Console]::WriteLine($app.DisplayVersion);",
        "[Console]::WriteLine($app.InstallLocation)"
    );
    let mut cmd = bear_player::system::program("powershell");
    let args = ["-NoProfile", "-NonInteractive", "-Command", script];
    output(cmd.args(args)).is_some_and(|text| setup(exe, &text))
}

#[cfg(any(windows, test))]
fn setup(exe: &Path, registration: &str) -> bool {
    let mut lines = registration.lines();
    if lines.next() != Some(CURRENT) {
        return false;
    }
    let Some(dir) = lines.next().filter(|s| !s.is_empty()) else {
        return false;
    };
    let expected = Path::new(dir).join("bear-player.exe");
    let expected = expected.as_os_str();
    exe.is_absolute() && exe.as_os_str().eq_ignore_ascii_case(expected)
}

#[cfg(not(windows))]
fn installed(exe: &Path) -> bool {
    let query = || bear_player::system::program("/usr/bin/dpkg-query");
    let fields = "-f=${Status} ${Version} ${Architecture}";
    let metadata = output(query().args(["-W", fields, "bear-player"]));
    let owned = output(query().args(["-L", "bear-player"]));
    let (Some(data), Some(files)) = (metadata, owned) else {
        return false;
    };
    packaged(exe, &data, &files, std::env::consts::ARCH)
}

#[cfg(any(not(windows), test))]
fn packaged(exe: &Path, data: &str, files: &str, arch: &str) -> bool {
    let arch = match arch {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        _ => return false,
    };
    let version = CURRENT.replace("-rc.", "~rc.");
    let path = "/usr/bin/bear-player";
    exe == Path::new(path)
        && files.lines().any(|line| line == path)
        && data.trim() == format!("install ok installed {version} {arch}")
}

pub(super) fn open_page(worker: &Worker) -> Result<Event> {
    browse(worker, format!("https://github.com/{REPO}/releases/latest"))
}

pub(super) fn notes_page(tag: &str) -> Result<String> {
    if tag != concat!("v", env!("CARGO_PKG_VERSION")) {
        super::version(tag.strip_prefix('v').unwrap_or(tag))?;
    }
    Ok(format!("https://github.com/{REPO}/releases/tag/{tag}"))
}

pub(super) fn browse(worker: &Worker, page: String) -> Result<Event> {
    #[cfg(windows)]
    let mut command = {
        let mut cmd = bear_player::system::program("rundll32");
        cmd.arg("url.dll,FileProtocolHandler");
        cmd
    };
    #[cfg(not(windows))]
    let mut command = bear_player::system::program("/usr/bin/xdg-open");
    worker.active()?;
    let status = command.arg(page).status();
    if status.is_ok_and(|s| s.success()) {
        Ok(Event::Opened)
    } else {
        Err("Could not open the GitHub download page")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_link_only_to_installed_or_validated_release_tags() {
        let page = notes_page("v1.2.3").unwrap();
        assert_eq!(
            page,
            "https://github.com/xTheBearx/bear-player/releases/tag/v1.2.3"
        );
        assert!(notes_page(&format!("v{CURRENT}")).is_ok());
        for tag in [
            "v1.2.3/../other",
            "1.2.3?query",
            "https://example.org",
            "latest",
        ] {
            assert!(notes_page(tag).is_err());
        }
    }

    #[test]
    fn portable_or_unrecognized_copies_can_only_open_the_download_page() {
        assert!(!allow_installer(true, || panic!("must skip probing")));
        assert!(!allow_installer(false, || false));
        assert!(allow_installer(false, || true));
    }

    #[test]
    fn setup_must_match_the_registered_folder_and_version() {
        let folder = std::env::temp_dir().join("Bear Player");
        let exe = folder.join("bear-player.exe");
        let details = format!("{CURRENT}\r\n{}\r\n", folder.display());
        assert!(setup(&exe, &details));
        assert!(!setup(&folder.join("copy.exe"), &details));
        assert!(!setup(&exe, &details.replace(CURRENT, "0.0.0")));
        assert!(!setup(&exe, ""));
    }

    #[test]
    fn debian_packages_need_ownership_version_and_architecture() {
        let bin = Path::new("/usr/bin/bear-player");
        let list = "/usr/bin\n/usr/bin/bear-player\n";
        for (arch, pkg) in [("x86_64", "amd64"), ("aarch64", "arm64")] {
            let debian = CURRENT.replace("-rc.", "~rc.");
            let data = format!("install ok installed {debian} {pkg}");
            assert!(packaged(bin, &data, list, arch));
            assert!(!packaged(bin, &data, "", arch));
            assert!(!packaged(bin, &data, list, "unknown"));
            let copy = Path::new("/tmp/bear-player");
            assert!(!packaged(copy, &data, list, arch));
            let old = data.replace(&debian, "0.0.0");
            assert!(!packaged(bin, &old, list, arch));
        }
    }
}
