//! Exercise the image timer and ordinary seeking in a mixed queue.

use super::input::press;
use crate::{
    Player,
    desktop::{Action, Menu, dials, integration, picture, view},
    engine,
};
use bear_player::{font::Font, text::extension};
use sdl2::{keyboard::Keycode as K, render::WindowCanvas};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub fn exercise(p: &mut Player, c: &mut WindowCanvas, f: &Font, dir: &Path) {
    let image = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .find(|e| extension(&e.path()) == "png")
        .unwrap()
        .path();
    native_entries(p, c, f, dir);
    let movie = dir.join("b.y4m");
    let gif = animation(dir);
    p.ingest(vec![image.clone(), image, movie, gif], true);
    p.wait_ready();
    photo_controls(p, c, f);
    manual(p, c, f);
    stops(p, c, f);
    gestures(p);
    shortcuts(p, c);
    timing(p, c);
    mixed_queue(p, c, f);
}

fn photo_controls(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    view::draw(c, f, p).unwrap();
    let center = p.ui.film.unwrap().center();
    let (x, y) = (center.x, center.y);
    p.ui.mouse = (x, y);
    assert!(matches!(p.wheel(1, false), Some(Action::Key(K::Up))));
    assert!(p.wheel(4, true).is_none());
    assert_eq!(p.ui.picture.zoom(), 200);
    assert!(p.press_film(x, y, 1).is_none());
    assert!(p.pan_image(x + 20, y - 10));
    view::draw(c, f, p).unwrap();
    p.let_go();
    assert!(!p.pan_image(x + 50, y));
    assert!(p.zoom_key(K::Minus));
    assert_eq!(p.ui.picture.zoom(), 175);
    assert!(p.zoom_key(K::KpPlus));
    assert!(p.zoom_key(K::Num0));
    assert_eq!(p.ui.picture.zoom(), 100);
    assert!(!p.playing && p.loader.interval == 0);
    p.repaint(picture::Adjustment::Zoom(800));
    p.prepare_video().unwrap();
    view::draw(c, f, p).unwrap();
}

fn manual(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    assert_eq!(p.loader.interval, 0);
    assert!(p.is_still() && !p.playing);
    p.tick(3600.).unwrap();
    assert_eq!((p.idx, p.pos), (0, 0.));
    for (k, index) in [(K::N, 1), (K::P, 0)] {
        view::draw(c, f, p).unwrap();
        press(p, c, &|a| matches!(a, Action::Key(key) if *key == k));
        p.wait_ready();
        assert_eq!(p.idx, index);
        assert_eq!(p.ui.picture.zoom(), 100);
        assert!(p.is_still() && !p.playing);
    }
}

fn stops(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    assert_eq!(engine::SLIDE_SECONDS, [0, 1, 2, 3, 5, 10, 15, 30]);
    for full in [true, false] {
        p.ui.full = full;
        view::draw(c, f, p).unwrap();
        let (left, width, top) = p.ui.track;
        assert!(width > 7);
        let buttons = &p.ui.buttons;
        assert!(!buttons.iter().any(|b| matches!(b.1, Action::Seek)));
        let manual = p.hit(left - 18, top + 22);
        assert!(matches!(manual, Some(Action::Interval)));
        for (i, seconds) in engine::SLIDE_SECONDS.into_iter().enumerate() {
            let x = left + (width * i as i32 + 3) / 7;
            assert!(matches!(p.hit(x, top + 14), Some(Action::Interval)));
            p.scrub(x);
            assert_eq!(p.loader.interval, i);
            assert_eq!(p.playing, i != 0);
            assert!(!p.loader.busy());
            let m = p.media.as_ref().unwrap();
            assert_eq!(m.output.shown, Some(0));
            if i != 0 {
                assert_eq!(m.duration(), f64::from(seconds));
            }
        }
        p.scrub(left);
        assert!(!p.playing);
    }
}

fn gestures(p: &mut Player) {
    let (left, width, top) = p.ui.track;
    p.ui.mouse = (left, top + 14);
    assert!(p.interval_wheel(1));
    assert_eq!(p.loader.interval, 1);
    p.grab_track(Action::Interval, left + width + 10, 1);
    assert!(p.ui.scrub);
    p.go_on(60.);
    assert_eq!((p.loader.interval, p.pos), (7, 0.));
    p.let_go();
    assert!(p.dial_key(K::Home, false));
    assert!(!p.playing);
    assert!(p.dial_key(K::End, false));
    assert!(p.playing);
    p.grab_track(Action::Interval, left + width, 2);
    assert!(!p.playing && !p.ui.scrub);
    assert!(p.dial_key(K::Escape, false));
    assert!(!p.dial_key(K::Right, false));
    // The previous file's timeline may still be on screen after a load.
    p.grab_track(Action::Seek, left + width, 1);
    assert!(!p.ui.scrub && !p.playing);
    assert_eq!(p.loader.interval, 0);
}

fn shortcuts(p: &mut Player, c: &mut WindowCanvas) {
    p.key(K::Space);
    assert!(p.playing);
    assert_eq!(p.media.as_ref().unwrap().duration(), 5.);
    p.scrub(p.ui.track.0);
    assert!(p.dial_key(K::Tab, false));
    assert!(p.dial_key(K::Right, false));
    assert_eq!(p.loader.interval, 1);
    assert!(p.dial_key(K::Left, false));
    assert_eq!(p.loader.interval, 0);
    assert!(!p.playing);
    for i in [1, 2, 3, 4, 5, 6, 7, 0] {
        p.action(Action::Key(K::I), c).unwrap();
        assert_eq!(p.loader.interval, i);
        assert_eq!(p.playing, i != 0);
    }
}

fn timing(p: &mut Player, c: &mut WindowCanvas) {
    let (left, width, _) = p.ui.track;
    p.scrub(left + width);
    p.tick(8.).unwrap();
    p.scrub(left + (4 * width + 3) / 7);
    assert_eq!(p.pos, 0.);
    let speed = p.speed;
    p.speed = 2.;
    p.tick(3.).unwrap();
    assert_eq!((p.idx, p.pos), (0, 3.));
    integration::exercise_slide(p, c);
    p.key(K::Space);
    // The idle audio device can close while paused. Its resync must
    // neither restart the timer nor discard the picture.
    p.seek_quietly();
    assert_eq!(p.media.as_ref().unwrap().output.shown, Some(0));
    p.tick(60.).unwrap();
    assert_eq!((p.idx, p.pos), (0, 3.));
    p.key(K::Space);
    p.tick(2.1).unwrap();
    p.speed = speed;
    p.wait_ready();
    assert_eq!(p.idx, 1);
    assert!(p.playing && p.is_still());
    assert_eq!(p.media.as_ref().unwrap().duration(), 5.);
}

fn mixed_queue(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    p.tick(5.1).unwrap();
    p.wait_ready();
    for i in [2, 3] {
        assert_eq!(p.idx, i);
        assert!(!p.is_still() && p.playing);
        view::draw(c, f, p).unwrap();
        let (left, width, top) = p.ui.track;
        let x = left + width / 2;
        assert!(matches!(p.hit(x, top + 14), Some(Action::Seek)));
        if i == 2 {
            assert!(!p.zoom_key(K::Plus));
            p.scrub(x);
            assert!((p.pos - 10.).abs() < 0.1);
            p.key(K::N);
            p.wait_ready();
        } else {
            let duration = p.media.as_ref().unwrap().duration();
            assert!((duration - 0.2).abs() < 1e-6);
        }
    }
    p.key(K::N);
    p.wait_ready();
    assert!(p.is_still());
    view::draw(c, f, p).unwrap();
    p.scrub(p.ui.track.0);
    p.tick(120.).unwrap();
    assert_eq!((p.idx, p.loader.interval), (0, 0));
    assert!(!p.playing);
}

fn animation(dir: &Path) -> PathBuf {
    // A one-pixel GIF with two frames, black then white.
    let mut data = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff".to_vec();
    for pixel in [0x44, 0x4c] {
        data.extend(b"!\xf9\x04\0\x0a\0\0\0"); // 100 ms per frame
        data.extend(b",\0\0\0\0\x01\0\x01\0\0\x02\x02");
        data.extend([pixel, 1, 0]);
    }
    data.push(b';');
    let path = dir.join("animation.gif");
    fs::write(&path, data).unwrap();
    path
}

fn native_entries(p: &mut Player, c: &mut WindowCanvas, f: &Font, dir: &Path) {
    let path = dir.join("sizes.ico");
    fs::write(&path, engine::test_photos::fixture("sizes.ico")).unwrap();
    p.ingest(vec![path.clone()], true);
    p.wait_ready();
    assert!(p.zoom_key(K::Num1));
    let pixels = |p: &Player| p.ui.picture.area((320, 240), 1.).size();
    assert_eq!(pixels(p), (16, 16));
    p.action(Action::Menu(Menu::Video), c).unwrap();
    view::draw(c, f, p).unwrap();
    use dials::Side::Pages;
    press(p, c, &|a| matches!(a, Action::Beside(Pages)));
    view::draw(c, f, p).unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Video));
    let rows = p.page_rows();
    assert!(rows[1].2 && !rows[0].2);
    press(p, c, &|a| matches!(a, Action::Page(0)));
    assert_eq!(p.ui.menu, None);
    p.wait_ready();
    assert_eq!(pixels(p), (8, 8));
    compare_stills(p, path.clone());
    assert!(p.zoom_key(K::Num0));
    fs::remove_file(path).unwrap();
}

fn compare_stills(p: &mut Player, path: PathBuf) {
    p.ui.compare.open(path);
    let end = Instant::now() + Duration::from_secs(5);
    while !p.ui.compare.poll(0.).unwrap() {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
    let r = p.ui.compare.reference.as_ref().unwrap();
    let side = p.ui.picture.side_area((100, 90), r);
    assert_eq!(side.size(), (16, 16));
    assert!(p.zoom_key(K::Num0));
    assert!(p.zoom_key(K::Plus));
    let r = p.ui.compare.reference.as_ref().unwrap();
    let side = p.ui.picture.side_area((100, 90), r);
    assert_eq!(side, p.ui.picture.area((100, 90), 1.));
    p.ui.compare.close();
}
