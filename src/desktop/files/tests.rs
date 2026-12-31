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

#[test]
fn preferences() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let file = dir.join("history.txt");
    // Nothing about played files is stored unless asked for.
    let mut h = profile(dir);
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
    let mut read = profile(dir);
    read.restore(&text).unwrap();
    assert!(read.look == Look::Light && read.accent == Some(2) && !read.keep);
    assert_eq!((read.size, read.channels), (Some(150), 6));
}

#[test]
fn history_is_bounded_and_removed_on_opt_out() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let file = dir.join("history.txt");
    let mut h = profile(dir);
    // Turned on, the list survives and stays limited.
    h.remember(true).unwrap();
    for i in 0..30 {
        h.record(Path::new(&format!("{i}.wav")), i as f64)
    }
    h.write().unwrap();
    let mut read = profile(dir);
    read.restore(&fs::read_to_string(dir.join("settings.txt")).unwrap())
        .unwrap();
    assert!(read.keep);
    read.list().unwrap();
    assert_eq!(read.recent.len(), 20);
    assert_eq!(read.recent[0].1, 29.);
    // Turned off, it is gone.
    read.remember(false).unwrap();
    assert!(!file.exists() && read.recent.is_empty());
}
#[test]
fn legacy_history_can_be_restored_after_invalid_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let file = dir.join("history.txt");
    // Lists of earlier versions had a colour in front and a skin behind.
    fs::write(&file, "2\n12.5\tmovie.mkv\nskin=Swiss Modern\n").unwrap();
    let mut old = profile(dir);
    assert!(
        old.restore("look=unknown\naccent=99\nsize=7\nchannels=5\n")
            .is_err()
    );
    assert_eq!(old.channels, 0);
    assert!(old.look == Look::Dark && old.accent.is_none() && old.size.is_none());
    old.remember(true).unwrap();
    assert_eq!(old.recent, [(PathBuf::from("movie.mkv"), 12.5)]);
}

#[test]
fn decoder_consent_is_never_saved_even_after_legacy_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = History {
        file: Some(dir.path().join("history.txt")),
        ..History::default()
    };
    h.restore("card=on\ndecode=on\n").unwrap();
    h.save().unwrap();
    let text = fs::read_to_string(h.settings().unwrap()).unwrap();
    assert!(text.contains("card=on"));
    assert!(!text.contains("decode="));
}

#[test]
fn legacy_history_requires_a_footer_even_after_complete_entries() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = profile(dir.path());
    fs::write(dir.path().join("history.txt"), "1\n1.5\tclip.mkv\n").unwrap();
    assert!(h.list().is_err());
    assert!(h.recent.is_empty());
}
