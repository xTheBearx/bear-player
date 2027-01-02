//! Exercise transport commands and audio devices through dummy SDL drivers.

use super::*;
#[path = "devices.rs"]
mod devices;

#[test]
fn transport() {
    if std::env::var("SDL_AUDIODRIVER").as_deref() != Ok("dummy") {
        return;
    }
    let ctx = sdl2::init().unwrap();

    let mut p = player(&ctx);
    assert!(p.audio.asleep() && p.audio.system().is_none());
    basic_transport(&mut p);
    assert!(p.audio.asleep() && p.audio.system().is_none());
    assert!(p.audio.devices().is_some() && p.audio.asleep());
    drain_video_backlog(&mut p);
    step_and_loop(&mut p);
    restart_after_scrub(&mut p);
    transition::exercise(&mut p);
    desktop::exercise::run(&mut p, &ctx);
    devices::exercise(&mut p, &ctx);
    engine::tests::exercise(&mut p);
    paused_inspector(&mut p);
}

pub(crate) fn player(ctx: &sdl2::Sdl) -> Player {
    let mut p = Player::idle(output::Output::start(ctx));
    assert!(p.stopped && !p.playing && p.media.is_none());
    assert_eq!((p.pos, p.head, p.volume, p.speed), (0., 0., 0.8, 1.));
    assert!(p.list.is_empty() && p.cc && !p.repeat);
    p.media = Media::decode(b"YUV4MPEG2 W2 H1 Cmono F1:1\nFRAME\n\x10\xeb")
        .map(|m| Playback::new(m).unwrap());
    p.playing = true;
    p.stopped = false;
    p
}

fn basic_transport(p: &mut Player) {
    p.wait_ready();
    p.tick(0.25).unwrap();
    assert_eq!(p.pos, 0.25);
    p.key(K::Space);
    p.wait_ready();
    p.tick(0.25).unwrap();
    assert_eq!(p.pos, 0.25);
    p.key(K::Space);
    p.key(K::Equals);
    p.wait_ready();
    p.tick(0.2).unwrap();
    assert_eq!(p.pos, 0.5);
    p.key(K::R);
    p.tick(0.5).unwrap();
    assert!(p.playing);
    assert_eq!(p.pos, 0.);
    p.key(K::C);
    assert!(!p.cc);
    p.key(K::H);
    assert_eq!(p.delay, 0.1);
    p.key(K::S);
    assert!(!p.playing);
}

fn check_deinterlace(p: &mut Player) {
    p.wait_ready();
    p.prepare_video().unwrap();
    let pixels = |p: &Player| {
        p.ui.adaptive
            .pixels(&p.media.as_ref().unwrap().output.frames[0])[6]
    };
    assert_eq!(pixels(p), 0);
    p.key(K::D);
    p.wait_ready();
    p.prepare_video().unwrap();
    assert_eq!(pixels(p), 255);
    p.key(K::D);
}

fn drain_video_backlog(p: &mut Player) {
    // Drain a four-frame delay without jumping over a picture.
    let mut clip = b"YUV4MPEG2 W2 H4 F25:1 It Cmono\n".to_vec();
    for _ in 0..8 {
        clip.extend_from_slice(b"FRAME\n\x10\x10\xeb\xeb\x10\x10\xeb\xeb");
    }
    p.media = Media::decode(&clip).map(|m| Playback::new(m).unwrap());
    p.speed = 1.;
    p.playing = true;
    p.repeat = false;
    p.seek(0.);
    check_deinterlace(p);
    let start = Instant::now();
    while p.media.as_ref().unwrap().buffered() < 4 {
        assert!(start.elapsed() < Duration::from_secs(5));
        p.wait_ready();
        std::thread::sleep(Duration::from_millis(1));
    }
    for n in 1..=4 {
        p.tick(if n == 1 { 0.165 } else { 0. }).unwrap();
        assert_eq!((p.pos * 25.) as usize, n);
    }
}
fn step_and_loop(p: &mut Player) {
    p.key(K::Comma);
    p.wait_ready();
    assert!(!p.playing);
    assert_eq!(p.pos, 0.12);
    p.key(K::LeftBracket);
    p.key(K::Period);
    p.wait_ready();
    assert_eq!(p.pos, 0.16);
    p.key(K::RightBracket);
    p.wait_ready();
    p.key(K::Space);
    p.tick(0.041).unwrap();
    assert_eq!(p.pos, 0.12);
    p.key(K::Backslash);
    assert_eq!(p.marks, [None; 2]);
    p.seek(0.24);
    p.tick(0.).unwrap();
    assert_eq!(p.pos, 0.24);
    p.key(K::S);
}
fn restart_after_scrub(p: &mut Player) {
    // A paused scrub to the right edge should display the last frame.
    // Play from there must restart without advancing the playlist.
    p.seek(10.);
    p.wait_ready();
    assert!(!p.playing);
    assert_eq!(p.pos, 0.32);
    p.key(K::Space);
    assert_eq!(p.pos, 0.);
    p.wait_ready();
    p.tick(0.041).unwrap();
    assert!(p.playing && p.pos > 0.);
    p.key(K::S);
}

fn paused_inspector(p: &mut Player) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("full.h264");
    fs::write(&path, fixtures::fixture("full.h264")).unwrap();
    p.media = Some(Playback::new(Media::playback(&path).unwrap()).unwrap());
    p.playing = false;
    p.ui.inspector = 0;
    p.seek(0.);
    p.wait_ready();
    let first = p.media.as_ref().unwrap().output.frames[0].clone();
    let before = p.ui.generation;
    for mode in [1, 2, 3, 0] {
        p.ui.inspector = mode;
        p.prepare_video().unwrap();
        p.wait_ready();
        let image = &p.media.as_ref().unwrap().output;
        assert_eq!(image.shown, Some(0));
        assert_eq!(image.info.is_some(), mode != 0);
        assert!(image.frames[0] == first);
        assert!(!p.playing);
        assert_eq!(p.ui.generation, before.wrapping_add(1));
    }
}
