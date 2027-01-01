//! Exercise interactive desktop controls under the dummy SDL drivers.

use super::{
    Action, Desktop, Layout, Menu, awake, bindings, captions, choices, filename, files, gallery,
    integration, library, mend, modal, picture, playlist as queue, preferences, session, sidecars,
    storage, view,
};
use crate::Player;
use bear_player::{
    font::Font,
    text::{extension, playlist},
};
use sdl2::{keyboard::Keycode as K, render::WindowCanvas};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

mod display;
mod input;
mod rows;
mod slides;
mod snapshot;
mod soundtracks;
#[cfg(unix)]
mod sparse;

pub(crate) fn run(p: &mut Player, ctx: &sdl2::Sdl) {
    let dir = workspace(p);
    let mut c = canvas(ctx);
    let font = test_font();
    scan_menu(p, &mut c);
    let data = view::seek::clips(&dir);
    p.ingest(vec![dir.clone()], true);
    p.wait_ready();

    startup(p, ctx, &font, &c);
    playback(p, &mut c, &font, &dir);
    let reference = double_speed(&dir, data.clone());
    compare(p, &mut c, &font, reference);
    tracks(p, &mut c, &font, &dir);
    let creator = c.texture_creator();
    let mut surface = view::Surface::new(&creator);

    display::exercise(p, &mut c, &font, &mut surface);
    history(p, &mut c, &dir, &data);
    slideshow(p, &mut c, &font, &dir);

    soundtracks::run(p, &mut c, &font, &dir);
    #[cfg(unix)]
    sparse::exercise(p, &dir);
    gallery::exercise(p, &mut c, &font, &dir);
    rows::exercise(p, &mut c, &font);
    preferences::exercise(p, &mut c, &font, &dir);
    session::exercise(p, &dir);
    fs::remove_dir_all(dir).unwrap()
}

fn workspace(p: &mut Player) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "bear-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    p.ui.history.file = Some(dir.join("history.txt"));
    p.repeat = false;
    p.speed = 1.;
    choices::exercise(p);

    dir
}

fn canvas(ctx: &sdl2::Sdl) -> WindowCanvas {
    ctx.video()
        .unwrap()
        .window("UI test", 1000, 580)
        .hidden()
        .build()
        .unwrap()
        .into_canvas()
        .software()
        .build()
        .unwrap()
}

fn test_font() -> Font {
    Font::from_bytes(
        fs::read(if cfg!(windows) {
            "C:/Windows/Fonts/segoeui.ttf"
        } else {
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
        })
        .unwrap(),
    )
    .unwrap()
}

fn scan_menu(p: &mut Player, c: &mut WindowCanvas) {
    // The session scan setting belongs to the File menu alone.
    let scan = crate::antivirus::enabled();
    p.ui.menu = Some(Menu::Video);
    p.action(Action::Scan, c).unwrap();
    assert!(p.ui.menu == Some(Menu::Video));
    p.ui.menu = None;
    p.action(Action::Scan, c).unwrap();
    assert_eq!(crate::antivirus::enabled(), scan);
    assert!(bindings::Bindings::parse("Ctrl+J = scan").is_err());
    assert!(bindings::Bindings::parse("WheelDown = scan").is_err());
}

fn startup(p: &mut Player, ctx: &sdl2::Sdl, font: &Font, c: &WindowCanvas) {
    view::seek::exercise(p, ctx, font);
    modal::exercise(ctx, c.window().id());
    awake::exercise(p, ctx);
    assert_eq!(p.list.len(), 3);
    picture::card_draws_the_same(&ctx.video().unwrap());
}

fn playback(p: &mut Player, c: &mut WindowCanvas, font: &Font, dir: &Path) {
    integration::exercise_transport(p, c);
    storage::tests::exercise(p, c);
    sidecars::exercise(p, dir, c);
    mend::exercise(p, c, font);
}

fn double_speed(dir: &Path, mut faster: Vec<u8>) -> PathBuf {
    let reference = dir.join("double.y4m");

    let k = faster.windows(3).position(|v| v == b"F1:").unwrap();
    faster[k + 1] = b'2';
    fs::write(&reference, faster).unwrap();

    reference
}

fn compare(p: &mut Player, c: &mut WindowCanvas, font: &Font, path: PathBuf) {
    p.ui.compare.open(path.clone());
    for time in [0., 3.5, 1., 12., 0.] {
        p.seek(time);
        p.wait_ready();

        wait_for_comparison(p, time);
        assert_eq!(
            p.ui.compare.reference.as_ref().unwrap().output.shown,
            Some(((2. * time) as usize).min(19))
        );
        p.action(Action::Key(K::F10), c).unwrap();
        view::draw(c, font, p).unwrap();
    }
    p.ui.inspector = 0;
    p.action(Action::Key(K::F7), c).unwrap();
    assert!(!p.ui.compare.active());
    fs::remove_file(path).unwrap();
}

fn wait_for_comparison(p: &mut Player, time: f64) {
    let until = Instant::now() + Duration::from_secs(5);
    while !p.ui.compare.poll(time).unwrap() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1))
    }
}

fn tracks(p: &mut Player, c: &mut WindowCanvas, font: &Font, dir: &Path) {
    assert_eq!(p.cues.len(), 1);
    p.key(K::PageDown);
    assert_eq!(p.pos, 4.);
    p.key(K::PageUp);
    assert_eq!(p.pos, 0.);
    p.action(Action::Jump(0), c).unwrap();
    p.action(Action::Sync(0), c).unwrap();
    assert_eq!(p.ui.sub.anchor, Some((0., 0.)));
    p.action(Action::ResetTiming, c).unwrap();
    assert!(p.ui.sub.anchor.is_none());
    captions::exercise(p, c, font);
    p.ui.captions
        .push(("Second".into(), vec![(0., 3., "Translation".into())]));
    p.action(Action::Second(Some(1)), c).unwrap();
    p.wait_ready();
    view::draw(c, font, p).unwrap();
    assert_eq!(p.ui.sub.second, Some(1));
    p.action(Action::Chapter(1), c).unwrap();
    assert_eq!(p.pos, 4.);
    p.wait_ready();

    export(p, c, font, dir);
}

fn export(p: &mut Player, c: &mut WindowCanvas, font: &Font, dir: &Path) {
    p.action(Action::Key(K::F8), c).unwrap();
    let started = Instant::now();
    while !p.msg.starts_with("Saved ") {
        p.update_capture(1000, 580);
        assert!(started.elapsed() < Duration::from_secs(5), "{}", p.msg);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .any(|e| extension(&e.path()) == "png")
    );
    p.ui.mouse = (200, 475);
    while p.ui.capture.tile.is_none() {
        p.update_capture(1000, 580);
        assert!(started.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    view::draw(c, font, p).unwrap();
    p.ui.mouse = (0, 0);
    p.update_capture(1000, 580);
    p.seek(6.);
    p.key(K::Space);
    assert!(p.ui.layout == Layout::Split);
}

fn history(p: &mut Player, c: &mut WindowCanvas, dir: &Path, data: &[u8]) {
    let path = dir.join("a.y4m");
    p.reorder(0, 2);
    assert_eq!(p.list[p.idx], path);
    for ext in ["pls", "m3u", "m3u8"] {
        let dest = dir.join(format!("saved.{ext}"));
        files::save(&dest, &p.list).unwrap();
        assert_eq!(playlist(&dest, &fs::read_to_string(&dest).unwrap()), p.list)
    }
    p.load(0);
    p.load(2);
    p.wait_ready();
    assert_eq!(p.pos, 6.);
    // Positions are kept for this session, but stored only on request.
    p.action(Action::Accent(Some(2)), c).unwrap();
    assert!(!dir.join("history.txt").exists());
    p.action(Action::Remember(true), c).unwrap();
    p.drain_storage().unwrap();
    let persisted = fs::read_to_string(dir.join("history.txt")).unwrap();
    assert!(persisted.starts_with("6\t"));
    let settings = fs::read_to_string(dir.join("settings.txt")).unwrap();
    assert!(settings.contains("accent=2") && settings.contains("recent=on"));

    named_queues(p, dir, data);
    assert_eq!(p.list[p.idx], path);

    watch_folder(p);
    shuffle(p, c);
}

fn named_queues(p: &mut Player, dir: &Path, data: &[u8]) {
    p.ui.lib.input = "Scene".into();
    p.save_named(true).unwrap();
    p.drain_storage().unwrap();
    p.discover();
    p.drain_storage().unwrap();
    assert_eq!(p.ui.lib.marks[0].2, 6.);
    p.ui.lib.input = "My queue".into();
    p.ui.lib.smart = false;
    p.save_named(false).unwrap();
    p.drain_storage().unwrap();
    p.ui.lib.input = "Episodes".into();
    p.ui.lib.smart = true;
    p.ui.lib.filter = 2;
    p.save_named(false).unwrap();
    p.drain_storage().unwrap();
    fs::write(dir.join("d.y4m"), data).unwrap();
    let n =
        p.ui.lib
            .saved
            .iter()
            .position(|p| extension(p) == "smart")
            .unwrap();
    p.open_saved(n).unwrap();
    p.wait_ready();
    assert_eq!(p.list.len(), 4);
    p.close_tab(1);
    p.wait_ready();
    assert_eq!(p.list.len(), 3);
}

fn watch_folder(p: &mut Player) {
    p.toggle_watch();
    let start = Instant::now();
    while !p.list.iter().any(|v| filename(v) == "d.y4m") {
        p.refresh_folder();
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    p.toggle_watch();
    p.list.truncate(3);
}

fn shuffle(p: &mut Player, c: &mut WindowCanvas) {
    p.action(Action::Key(K::X), c).unwrap();
    let mut visited = vec![p.idx];
    for _ in 0..2 {
        p.advance(false);
        assert!(!visited.contains(&p.idx));
        visited.push(p.idx)
    }
    p.previous();
    assert_eq!(p.idx, visited[1]);
    p.key(K::R);
    p.key(K::R);
    assert!(p.ui.repeat_all && !p.repeat);
    p.clear();
    p.ui = Desktop::default();
}

fn slideshow(p: &mut Player, c: &mut WindowCanvas, font: &Font, dir: &Path) {
    slides::exercise(p, c, font, dir);
    let films = ["a", "b", "c"].map(|n| dir.join(format!("{n}.y4m")));
    library::exercise(p, c, font, films.to_vec());
    queue::exercise(p, c, font, dir);
    p.clear();
    p.ui = Desktop::default();
}
