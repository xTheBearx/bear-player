//! Check that profile errors never authorize destructive migrations.

use super::*;

fn profile(dir: &Path) -> History {
    History {
        file: Some(dir.join("history.txt")),
        ..History::default()
    }
}

#[test]
fn damaged_history_survives_enable_checkpoint_and_exit() {
    for invalid in [
        &b"15\t/home/movies/good.mp4\n3\tbad-\xff.mp4\n"[..],
        b"1\tgood.mp4\npartial",
        b"NaN\tmovie.mp4\n",
        b"1\t\n",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut h = profile(dir.path());
        let path = dir.path().join("history.txt");
        fs::write(&path, invalid).unwrap();
        let result = h.remember(true);
        h.record(Path::new("new.mov"), 7.);
        let _ = h.write_soon();
        let _ = h.write();
        assert_eq!(fs::read(&path).unwrap(), invalid);
        assert!(result.is_err());
        assert!(!h.keep);
    }
}

#[test]
fn damaged_settings_do_not_trigger_migration() {
    let dir = tempfile::tempdir().unwrap();
    let name = "desktop::files::tests::profile_child";
    let ok = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("XDG_CONFIG_HOME", dir.path())
        .env("APPDATA", dir.path())
        .env("PROFILE_CHILD", dir.path())
        .status()
        .unwrap();
    assert!(ok.success());
    assert!(dir.path().join("tested").exists());
}

#[test]
fn profile_child() {
    let Some(home) = std::env::var_os("PROFILE_CHILD") else {
        return;
    };
    let dir = PathBuf::from(home);
    let folder = dir.join("bear-player");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("history.txt"), b"12\tgood.mp4\n").unwrap();
    let path = folder.join("settings.txt");
    let data = b"recent=on\nlook=Light\nsize=150\n\xff\n";
    fs::write(&path, data).unwrap();
    let (h, legacy) = History::read(false);
    let _ = h.save();
    assert_eq!(fs::read(path).unwrap(), data);
    assert!(!legacy);
    fs::write(dir.join("tested"), "").unwrap();
}

#[test]
fn only_missing_settings_allow_legacy_migration() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = profile(dir.path());
    fs::write(h.file.as_ref().unwrap(), "0\tplay.mp4\n").unwrap();
    let path = h.settings().unwrap();
    assert!(h.load().unwrap());
    for invalid in ["", "recent=on\nnew=on", "recent=on\nskip", "card=o"] {
        fs::write(&path, invalid).unwrap();
        assert!(h.load().is_err());
        assert!(!h.keep);
    }
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(h.load().is_err());
}

#[test]
fn history_can_be_repaired_or_explicitly_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = profile(dir.path());
    let path = dir.path().join("history.txt");
    fs::create_dir(&path).unwrap();
    assert!(h.remember(true).is_err());
    fs::remove_dir(&path).unwrap();
    let full = (0..21).map(|i| format!("{i}\tf{i}\n")).collect::<String>();
    fs::write(&path, full + "bad").unwrap();
    assert!(h.remember(true).is_err());
    assert!(h.recent.is_empty());
    h.forget().unwrap();
    assert!(!path.exists());
    fs::write(&path, "").unwrap();
    h.remember(true).unwrap();
    assert!(h.keep);
}
