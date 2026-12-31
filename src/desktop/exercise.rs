//! Exercise interactive desktop controls under the dummy SDL drivers.

use super::*;

mod slides;
mod snapshot;

pub fn exercise(p: &mut Player, ctx: &sdl2::Sdl) {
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
    let mut c = ctx
        .video()
        .unwrap()
        .window("UI test", 1000, 580)
        .hidden()
        .build()
        .unwrap()
        .into_canvas()
        .software()
        .build()
        .unwrap();
    let font = Font::from_bytes(
        fs::read(if cfg!(windows) {
            "C:/Windows/Fonts/segoeui.ttf"
        } else {
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
        })
        .unwrap(),
    )
    .unwrap();
    // The session scan setting belongs to the File menu alone.
    let scan = crate::antivirus::enabled();
    p.ui.menu = Some(Menu::Video);
    p.action(Action::Scan, &mut c).unwrap();
    assert!(p.ui.menu == Some(Menu::Video));
    p.ui.menu = None;
    p.action(Action::Scan, &mut c).unwrap();
    assert_eq!(crate::antivirus::enabled(), scan);
    assert!(bindings::Bindings::parse("Ctrl+J = scan").is_err());
    assert!(bindings::Bindings::parse("WheelDown = scan").is_err());
    let data = view::seek::clips(&dir);
    p.ingest(vec![dir.clone()], true);
    p.wait_ready();
    view::seek::exercise(p, ctx, &font);
    modal::exercise(ctx, c.window().id());
    awake::exercise(p, ctx);
    assert_eq!(p.list.len(), 3);
    picture::card_draws_the_same(&ctx.video().unwrap());
    integration::exercise_transport(p, &mut c);
    storage::tests::exercise(p, &mut c);
    sidecars::exercise(p, &dir, &mut c);
    mend::exercise(p, &mut c, &font);
    compare_video(p, &mut c, &font, &dir, data.clone());
    tracks_and_export(p, &mut c, &font, &dir);
    let creator = c.texture_creator();
    let mut surface = view::Surface::new(&creator);
    c.window_mut().set_size(860, 480).unwrap();

    layouts(p, &mut c, &font, &mut surface);
    fullscreen(p, &mut c, &font, &mut surface);
    file_types(p, &mut c, &font, &mut surface);
    volume(p, &mut c, &font, &mut surface);
    resizing(p, &mut c, &font);
    overlays(p, &mut c, &font);
    history(p, &mut c, &dir, &data);
    slideshow(p, &mut c, &font, &dir);
    audio(p, &mut c, &font, &dir);
    switch_tracks(p, &mut c);
    #[cfg(unix)]
    large_files(p, &dir);
    gallery::exercise(p, &mut c, &font, &dir);
    preferences::exercise(p, &dir);
    session::exercise(p, &dir);
    fs::remove_dir_all(dir).unwrap()
}

fn press(p: &mut Player, c: &mut WindowCanvas, wanted: &dyn Fn(&Action) -> bool) {
    let area = p.ui.buttons.iter().rev().find(|b| wanted(&b.1)).unwrap().0;
    let action = p.hit(area.center().x, area.center().y).unwrap();
    assert!(wanted(&action));
    p.action(action, c).unwrap()
}

fn compare_video(
    p: &mut Player,
    c: &mut WindowCanvas,
    font: &Font,
    dir: &std::path::Path,
    mut faster: Vec<u8>,
) {
    let reference = dir.join("double.y4m");

    let k = faster.windows(3).position(|v| v == b"F1:").unwrap();
    faster[k + 1] = b'2';
    fs::write(&reference, faster).unwrap();
    p.ui.compare.open(reference.clone());
    for time in [0., 3.5, 1., 12., 0.] {
        p.seek(time);
        p.wait_ready();
        let until = Instant::now() + Duration::from_secs(5);
        while !p.ui.compare.poll(time).unwrap() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(1))
        }
        assert_eq!(
            p.ui.compare.reference.as_ref().unwrap().shown,
            Some(((2. * time) as usize).min(19))
        );
        p.action(Action::Key(K::F10), c).unwrap();
        view::draw(c, font, p).unwrap();
    }
    p.ui.inspector = 0;
    p.action(Action::Key(K::F7), c).unwrap();
    assert!(!p.ui.compare.active());
    fs::remove_file(reference).unwrap();
}

fn tracks_and_export(p: &mut Player, c: &mut WindowCanvas, font: &Font, dir: &std::path::Path) {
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

fn layouts(p: &mut Player, c: &mut WindowCanvas, font: &Font, surface: &mut view::Surface) {
    for look in Look::ALL {
        view::present(surface, c, font, p).unwrap();
        press(p, c, &|a| matches!(a, Action::Menu(Menu::View)));
        view::present(surface, c, font, p).unwrap();
        press(p, c, &|a| matches!(a, Action::SelectLook(v) if *v == look));
        assert_eq!(p.ui.history.look, look);
        assert!(p.ui.menu.is_none());
        let t = look.theme(None);
        for v in [Layout::Cinema, Layout::Compact, Layout::Split] {
            view::present(surface, c, font, p).unwrap();
            press(p, c, &|a| matches!(a, Action::View(l) if *l == v));
            view::present(surface, c, font, p).unwrap();
            let tracks = |p: &Player| p.ui.buttons.iter().any(|b| matches!(b.1, Action::Track(_)));
            assert!(tracks(p) == (v != Layout::Cinema));
            press(p, c, &|a| matches!(a, Action::Details));
            view::present(surface, c, font, p).unwrap();
            assert!(p.ui.facts && !tracks(p));
            assert!(p.ui.buttons.iter().any(|b| matches!(b.1, Action::Copy)));
            press(p, c, &|a| matches!(a, Action::Details));
            // Direct3D gives the picture away once it is shown.
            if v == Layout::Split && !c.info().name.starts_with("direct3d") {
                view::present(surface, c, font, p).unwrap();
                let pixel = c
                    .read_pixels(Rect::new(845, 300, 1, 1), PixelFormatEnum::RGB24)
                    .unwrap();
                assert_eq!(pixel, [t.panel.r, t.panel.g, t.panel.b]);
            }
            assert!(!p.playing);
            assert_eq!(p.pos, 6.);
        }
    }
}

fn fullscreen(p: &mut Player, c: &mut WindowCanvas, font: &Font, surface: &mut view::Surface) {
    // Full screen: the controls float, dark in either look.
    p.ui.history.look = Look::Light;
    p.ui.full = true;
    view::present(surface, c, font, p).unwrap();
    assert!(
        p.ui.buttons
            .iter()
            .all(|b| !matches!(b.1, Action::View(_) | Action::Track(_)))
    );
    press(p, c, &|a| matches!(a, Action::Details));
    view::present(surface, c, font, p).unwrap();
    super::decoder::exercise(p, c, font, surface);
    p.action(Action::Hide, c).unwrap();
    assert_eq!(p.facts().unwrap().get("Video", "Decoded by"), None);
    assert!(p.ui.buttons.iter().any(|b| matches!(b.1, Action::Copy)));
    press(p, c, &|a| matches!(a, Action::ToggleQueue));
    view::present(surface, c, font, p).unwrap();
    assert!(p.ui.buttons.iter().any(|b| matches!(b.1, Action::Track(_))));
    press(p, c, &|a| matches!(a, Action::ToggleQueue));
    press(p, c, &|a| matches!(a, Action::Menu(Menu::Main)));
    view::present(surface, c, font, p).unwrap();
    press(p, c, &|a| matches!(a, Action::Menu(Menu::Audio)));
    view::present(surface, c, font, p).unwrap();
    press(p, c, &|a| matches!(a, Action::Menu(Menu::Main)));
    p.action(Action::Hide, c).unwrap();
    let (left, width, _) = p.ui.track;
    assert!(left > 40);
    p.scrub(left + width / 2);
    assert!((p.pos - 10.).abs() < 0.1);
    p.seek(6.);
    p.ui.full = false;
    p.ui.history.look = Look::Dark;
    view::present(surface, c, font, p).unwrap();
}

fn file_types(p: &mut Player, c: &mut WindowCanvas, font: &Font, surface: &mut view::Surface) {
    let facts = p.loader.details().unwrap();
    assert_eq!(facts.get("File", "Name"), Some("a.y4m"));
    assert_eq!(facts.get("Video", "Picture size"), Some("2 × 1"));
    p.action(Action::Menu(Menu::Defaults), c).unwrap();
    for group in 0..associations::GROUPS.len() {
        p.action(Action::Group(group), c).unwrap();
        view::present(surface, c, font, p).unwrap();
        let mut visible = 0;
        for (r, a) in &p.ui.buttons {
            if let Action::FileType(i) = a {
                assert_eq!(associations::TYPES[*i].group, group);
                assert!(
                    matches!(p.hit(r.center().x,r.center().y),Some(Action::FileType(j)) if j==*i)
                );
                visible += 1;
            }
        }
        assert_eq!(
            visible,
            associations::TYPES
                .iter()
                .filter(|t| t.group == group)
                .count()
        );
        let button =
            p.ui.buttons
                .iter()
                .find(|v| matches!(v.1, Action::FileType(_)))
                .unwrap();
        let point = button.0.center();
        let first = p.hit(point.x, point.y).unwrap();
        assert!(matches!(first, Action::FileType(_)));
        p.action(first, c).unwrap();
        assert_eq!(p.ui.defaults.selected.len(), group + 1);
    }
    p.action(Action::Hide, c).unwrap();
    p.action(Action::Menu(Menu::Defaults), c).unwrap();
    assert!(p.ui.defaults.selected.is_empty());
    assert!(!p.ui.defaults.busy());
    p.action(Action::Hide, c).unwrap();
}

fn volume(p: &mut Player, c: &mut WindowCanvas, font: &Font, surface: &mut view::Surface) {
    c.window_mut().set_size(1100, 680).unwrap();
    view::present(surface, c, font, p).unwrap();
    let before = p.volume;
    let area =
        p.ui.buttons
            .iter()
            .find(|b| matches!(b.1, Action::Volume))
            .unwrap()
            .0;
    assert!(matches!(
        p.hit(area.center().x, area.center().y),
        Some(Action::Volume)
    ));
    p.ui.dial = Some((area.x(), area.width() as i32));
    p.slide(area.right() + 50);
    assert_eq!(p.volume, LOUDEST);
    p.slide(area.x() + area.width() as i32 * 2 / 3 + 1);
    assert_eq!(p.volume, 1.);
    // The keys go on from there in steps, up to the same end.
    for (key, count, end) in [(K::Up, 3, 1.15), (K::Up, 30, LOUDEST), (K::Down, 10, 1.)] {
        for _ in 0..count {
            p.action(Action::Key(key), c).unwrap()
        }
        assert_eq!(p.volume, end)
    }
    p.slide(area.left() - 50);
    assert_eq!(p.volume, 0.);
    p.volume = before;
    p.ui.dial = None;
    c.window_mut().set_size(1000, 580).unwrap();
}

fn resizing(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    for m in [
        Menu::Disc,
        Menu::Servers,
        Menu::Files,
        Menu::Updates,
        Menu::Recent,
        Menu::Library,
        Menu::Search,
        Menu::Saved,
        Menu::Tabs,
        Menu::AddTo,
        Menu::Marks,
        Menu::Audio,
        Menu::Sound,
        Menu::Devices,
        Menu::Subtitles,
        Menu::Style,
        Menu::Find,
        Menu::Align,
        Menu::Secondary,
        Menu::Video,
        Menu::Chapters,
        Menu::Color,
        Menu::View,
        Menu::Size,
        Menu::Play,
    ] {
        p.action(Action::Menu(m), c).unwrap();
        view::draw(c, font, p).unwrap();
        // Everything keeps its place when the interface is larger. Letters
        // may be a little narrower.
        let small: Vec<_> = p.ui.buttons.iter().map(|b| b.0).collect();
        c.window_mut().set_size(1500, 870).unwrap();
        zoom::with(1.5, || view::draw(c, font, p)).unwrap();
        assert_eq!(small.len(), p.ui.buttons.len());
        for (a, (b, _)) in small.into_iter().zip(&p.ui.buttons) {
            let far = |a: i32, b: i32| (a - b).abs() > 12;
            assert!(
                !far(a.x(), b.x()) && !far(a.right(), b.right()),
                "{a:?} {b:?}"
            );
            assert_eq!((a.y(), a.height()), (b.y(), b.height()));
        }
        c.window_mut().set_size(1000, 580).unwrap();
    }
}

fn overlays(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    let has_marker = |p: &Player, key| {
        p.ui.buttons
            .iter()
            .any(|(_, a)| matches!(a, Action::Key(k) if *k == key))
    };
    for live in [false, true] {
        p.media.as_mut().unwrap().live = live;
        view::draw(c, font, p).unwrap();
        for k in [K::LeftBracket, K::RightBracket] {
            assert_eq!(has_marker(p, k), !live);
        }
    }
    p.media.as_mut().unwrap().live = false;
    check_outputs(p, c, font);
    dials::exercise(p, c, font);
    sound::exercise(p, c, font);
    cascade::exercise(p, c, font);
    keys::exercise(p, c, font);
    disc_overlays(p, c, font);
}

fn check_outputs(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    p.action(Action::Menu(Menu::Audio), c).unwrap();
    let devices = Action::Beside(dials::Side::List(Menu::Devices));
    p.action(devices, c).unwrap();
    // A redraw must only use the saved list, even if actual devices differ.
    p.ui.output_devices = vec!["Front".into(), "Rear".into()];
    p.let_go();
    view::draw(c, font, p).unwrap();
    let buttons: Vec<_> =
        p.ui.buttons
            .iter()
            .filter_map(|(_, action)| {
                if let Action::Device(i) = action {
                    Some(*i)
                } else {
                    None
                }
            })
            .collect();
    assert_eq!(buttons, [None, Some(0), Some(1)]);
    p.action(Action::Hide, c).unwrap();
}

fn disc_overlays(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    p.action(Action::Menu(Menu::Disc), c).unwrap();
    p.ui.disc_picture = Some(bear_player::dvd::MenuPicture::still(
        160,
        120,
        vec![80; 160 * 120 * 3],
        vec![(2, [40, 30, 120, 90])],
    ));
    view::draw(c, font, p).unwrap();
    assert!(matches!(p.hit(330, 317), Some(Action::DiscButton(2))));
    assert!(matches!(p.hit(30, 90), Some(Action::Hide)));
    p.ui.menu = None;
    p.ui.disc_picture = None;
    let size = c.window().size();
    p.action(Action::Key(K::Y), c).unwrap();
    assert!(p.ui.pip.is_some());
    p.action(Action::Key(K::Y), c).unwrap();
    assert_eq!(c.window().size(), size);
    p.ui.hidden = true;
    view::draw(c, font, p).unwrap();
    assert!(p.ui.buttons.is_empty());
    p.ui.hidden = false;
}

fn history(p: &mut Player, c: &mut WindowCanvas, dir: &std::path::Path, data: &[u8]) {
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
    assert_eq!(p.list[p.idx], path);
    p.toggle_watch();
    let start = Instant::now();
    while !p.list.iter().any(|v| filename(v) == "d.y4m") {
        p.refresh_folder();
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    p.toggle_watch();
    p.list.truncate(3);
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

fn slideshow(p: &mut Player, c: &mut WindowCanvas, font: &Font, dir: &std::path::Path) {
    slides::exercise(p, c, font, dir);
    let films = ["a", "b", "c"].map(|n| dir.join(format!("{n}.y4m")));
    library::exercise(p, c, font, films.to_vec());
    playlist::exercise(p, c, font, dir);
    p.clear();
    p.ui = Desktop::default();
}

fn audio(p: &mut Player, c: &mut WindowCanvas, font: &Font, dir: &std::path::Path) {
    let wave = dir.join("song.wav");
    let mut bytes = b"RIFF".to_vec();
    bytes.extend(9636u32.to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend([1, 0, 1, 0]);
    bytes.extend(48000u32.to_le_bytes());
    bytes.extend(96000u32.to_le_bytes());
    bytes.extend([2, 0, 16, 0]);
    bytes.extend(b"data");
    bytes.extend(9600u32.to_le_bytes());
    bytes.extend([17u8; 9600]);
    fs::write(&wave, bytes).unwrap();
    let mut cover = Vec::new();
    bear_player::png::encode(&mut cover, 1, 1, &[10, 20, 30]).unwrap();
    fs::write(dir.join("cover.png"), cover).unwrap();
    p.ingest(vec![wave.clone()], true);
    p.wait_ready();
    assert_eq!(
        p.media.as_ref().unwrap().art.as_ref().unwrap().data,
        [10, 20, 30]
    );
    view::draw(c, font, p).unwrap();
    p.wait_ready();
    p.sound.delay = 50;
    p.seek(0.);
    p.wait_ready();
    let m = p.media.as_ref().unwrap();
    assert_eq!(m.sample(2399), Some([0.; 2]));
    assert_ne!(m.sample(2400), Some([0.; 2]));
    p.sound.delay = -50;
    p.seek(0.);
    p.wait_ready();
    let m = p.media.as_ref().unwrap();
    assert_eq!(m.sample(2400), Some([0.; 2]));
    assert_ne!(m.sample(0), Some([0.; 2]));
    p.sound.delay = 0;
    p.seek(0.);
    p.wait_ready();
    for _ in 0..2000 {
        p.key(K::Space);
        let before = (p.pos, p.head, p.audio.size());
        p.tick(0.1).unwrap();
        assert_eq!(before, (p.pos, p.head, p.audio.size()));
        p.key(K::Space);
    }
    p.clear();
    for fade in [0, 1] {
        p.fade = fade;
        p.ingest(vec![wave.clone(), wave.clone()], true);
        p.wait_ready();
        let start = Instant::now();
        while !p.next_ready() {
            p.preload();
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
        p.tick(0.).unwrap();
        assert_eq!(p.idx, 1);
        assert!(p.queued() > 0);
        if fade == 1 {
            assert!((p.head - 0.05).abs() < 0.001)
        } else {
            assert_eq!(p.head, 0.)
        }
        p.clear();
        assert!(p.facts().is_none());
    }
    p.fade = 0;
}

fn switch_tracks(p: &mut Player, c: &mut WindowCanvas) {
    if let Some(path) = std::env::var_os("BEAR_TEST_MOVIE") {
        p.ingest(vec![path.into()], true);
        p.wait_ready();
        p.tick(0.04).unwrap();
        p.key(K::Space);
        p.seek(0.32);
        p.wait_ready();
        p.tick(0.04).unwrap();
        assert_eq!(p.pos, 0.32);
        p.wait_ready();
        let frame = p.media.as_ref().unwrap().frames[0].clone();
        p.action(Action::Audio(1), c).unwrap();
        p.wait_ready();
        assert_eq!(p.ui.audio_index, 1);
        p.action(Action::Subtitle(0), c).unwrap();
        assert_eq!(p.cues[0].2.trim(), "Bear test");
        assert!(!p.playing);
        assert_eq!(p.pos, 0.32);
        p.wait_ready();
        assert!(p.media.as_ref().unwrap().frames[0] == frame);
        p.key(K::Space);
        p.tick(0.04).unwrap();
        assert!(p.head > 0.32);
        p.seek(0.04);
        p.wait_ready();
        p.clear();
    }
}

#[cfg(unix)]
fn large_files(p: &mut Player, dir: &std::path::Path) {
    use std::io::{Seek, SeekFrom, Write};
    let big = dir.join("large.rf64");
    let mut f = fs::File::create(&big).unwrap();
    let len = (1u64 << 32) + 131072;
    f.write_all(b"RF64\xff\xff\xff\xffWAVEds64\x1c\0\0\0")
        .unwrap();
    for n in [len + 72, len, len / 2] {
        f.write_all(&n.to_le_bytes()).unwrap()
    }
    f.write_all(
        b"\0\0\0\0fmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\
            \x80\x3e\0\0\x02\0\x10\0data\xff\xff\xff\xff",
    )
    .unwrap();
    f.set_len(80 + len).unwrap();
    f.seek(SeekFrom::Start(80 + (1u64 << 32) + 16000)).unwrap();
    f.write_all(&16384i16.to_le_bytes()).unwrap();
    drop(f);
    p.ingest(vec![big], true);
    p.wait_ready();
    p.tick(0.1).unwrap();
    assert!(p.playing);
    p.key(K::Space);
    let t = (1u64 << 32) as f64 / 16000. + 1.;
    p.seek(t);
    p.wait_ready();
    p.tick(0.3).unwrap();
    assert_eq!(p.pos, t);
    let m = p.media.as_mut().unwrap();
    assert!(m.is_streaming());
    assert_eq!(m.sample((t * 8000.) as usize).unwrap(), [0.5; 2]);
    assert!(m.samples.len() <= 32768);
    p.key(K::Space);
    p.tick(0.1).unwrap();
    assert!(p.head > t);
    p.key(K::Space);
    p.seek(2.);
    p.tick(0.2).unwrap();
    assert_eq!(p.pos, 2.);
    p.clear();
    // Exercise the real pause/seek loop with video frames on both
    // sides of 2^32, without allocating four GiB on a CI runner.
    let movie = dir.join("big.y4m");
    let mut f = fs::File::create(&movie).unwrap();
    let header = b"YUV4MPEG2 W2 H1 F25:1 Cmono\n";
    f.write_all(header).unwrap();
    f.write_all(b"FRAME\n\x10\x10").unwrap();
    let frame = 1usize << 29;
    f.seek(SeekFrom::Start(header.len() as u64 + 8 * frame as u64))
        .unwrap();
    f.write_all(b"FRAME\n\xeb\xebFRAME\n\x10\x10").unwrap();
    drop(f);
    p.ingest(vec![movie], true);
    p.wait_ready();
    p.key(K::Space);
    let t = frame as f64 / 25.;
    p.seek(t);
    p.wait_ready();
    p.tick(1.).unwrap();
    assert_eq!(p.pos, t);
    assert_eq!(p.media.as_ref().unwrap().frames, [vec![255; 6]]);
    p.key(K::Space);
    p.wait_ready();
    resume_one_frame(p);
    p.wait_ready();
    assert_eq!(p.media.as_ref().unwrap().frames, [vec![0; 6]]);
    p.seek(0.);
    p.wait_ready();
    p.clear()
}

#[cfg(unix)]
fn resume_one_frame(p: &mut Player) {
    let previous = p.pos;
    let start = Instant::now();
    p.tick(0.041).unwrap();
    // The isolated worker may still be delivering the next picture.
    // Retry the same requested instant without running the clock ahead.
    while p.pos == previous {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
        p.tick(0.).unwrap();
    }
}
