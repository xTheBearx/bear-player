//! Check page ownership, navigation, filtering and real desktop selection.
use super::*;

#[test]
fn only_plain_local_images_are_listed() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["b.PNG", "a.jpg", "song.mp3", "playlist.m3u"] {
        fs::write(dir.path().join(name), []).unwrap();
    }
    fs::create_dir(dir.path().join("folder.gif")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("b.PNG", dir.path().join("link.png")).unwrap();
    let path = dir.path().join("b.PNG");
    assert_eq!(folder(&path).unwrap(), [dir.path().join("a.jpg"), path]);
    assert!(!local(Path::new("https://server/cover.png")));
    assert!(!local(Path::new("//server/share/cover.png")));
}

#[test]
fn late_previews_from_other_pages_and_windows_are_ignored() {
    let mut browser = Browser {
        source: "cover.png".into(),
        resume: false,
        selected: 0,
        files: vec!["cover.png".into(); PAGE + 2],
        status: String::new(),
        tiles: Default::default(),
        scanning: false,
    };
    browser.answer(Answer::Tile(3, 0, vec![1]), 3);
    assert!(browser.tiles[0].is_some());
    assert!(crate::wake::take_invalid());
    browser.navigate(K::PageDown);
    browser.answer(Answer::Tile(3, 0, vec![1]), 3);
    browser.answer(Answer::Tile(1, PAGE, vec![1]), 3);
    assert!(browser.tiles[0].is_none());
    assert!(!crate::wake::take_invalid());
    browser.navigate(K::Down);
    assert_eq!(browser.selected, PAGE + 1);
    browser.navigate(K::Home);
    browser.navigate(K::Left);
    assert_eq!(browser.selected, 0);
}

pub(in crate::desktop) fn exercise(
    player: &mut Player,
    canvas: &mut WindowCanvas,
    font: &Font,
    dir: &Path,
) {
    let (p, c) = (player, canvas);
    let root = dir.join("gallery");
    fs::create_dir(&root).unwrap();
    let paths = ["a.png", "b.png"].map(|n| root.join(n));
    for path in &paths {
        fs::write(path, include_bytes!("../../../packaging/icon.png")).unwrap();
    }
    p.ingest(vec![paths[0].clone()], true);
    p.wait_ready();
    p.gallery_action(Command::Browse);
    let start = Instant::now();
    while p.ui.gallery.browser.as_ref().unwrap().scanning {
        p.gallery_tick();
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    check_gallery(p, c, font);
    assert!(p.gallery_key(K::Return));
    p.wait_ready();
    assert_eq!(p.list, paths);
    assert_eq!(p.idx, 1);
    assert!(!p.ui.gallery.active());
}

fn check_gallery(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    let prior = p.ui.labels.enabled;
    p.ui.labels.enabled = true;
    view::draw(c, f, p).unwrap();
    access::gallery_selection(p, "a.png");
    assert!(p.gallery_key(K::Right));
    view::draw(c, f, p).unwrap();
    access::gallery_selection(p, "b.png");
    p.ui.labels.enabled = prior;
}
