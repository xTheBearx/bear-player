//! Prove that grants end, queued opens are replaced and isolation returns.
use super::*;

#[test]
fn file_consent_expires_even_for_the_same_path() {
    let item = Path::new("one.mkv");
    let mut grant = Decoder {
        scope: Some(Scope::File),
        target: Some(item.to_owned()),
        ..Default::default()
    };
    assert!(grant.permits(item, false));
    assert!(!grant.permits(item, true));
    assert!(!grant.permits(Path::new("two.mkv"), false));
    grant.select(Some(item));
    assert!(!grant.permits(item, false));
    assert_eq!(grant.scope, None);
}

#[test]
fn session_consent_is_temporary_and_limited_to_local_video() {
    let mut grant = Decoder {
        scope: Some(Scope::Session),
        ..Default::default()
    };
    for name in [
        "https://example.invalid/one.mp4",
        "rtsp://test/one.mkv",
        r"\\server\file.mp4",
        "//server/item.mp4",
        "disc.ifo",
        "a.m3u",
        "photo.png",
        "song.wav",
    ] {
        let item = Path::new(name);
        grant.select(Some(item));
        assert!(!grant.permits(item, false), "{name}");
    }
    let local = Path::new("local.MP4");
    grant.select(Some(local));
    assert!(grant.permits(local, false));
    assert!(!grant.permits(local, true));
    grant.revoke();
    grant.select(Some(local));
    assert!(!grant.permits(local, false));
    assert!(!Decoder::default().permits(local, false));
}

fn ask(p: &mut Player, c: &mut WindowCanvas) -> u64 {
    p.ui.menu = Some(Menu::Video);
    p.action(Action::Decode, c).unwrap();
    let Some(Menu::Decoder(id)) = p.ui.menu else {
        panic!("Expected hardware decoding confirmation")
    };
    id
}

fn approve(p: &mut Player, c: &mut WindowCanvas, session: bool) {
    let id = ask(p, c);
    p.action(Action::Consent(id, session), c).unwrap();
    p.wait_ready();
    assert!(!p.media.as_ref().unwrap().isolated());
}

fn protected(p: &mut Player) {
    p.wait_ready();
    assert!(p.media.as_ref().unwrap().isolated());
    assert!(p.report().iter().any(|l| l == "Decoder isolation on"));
    assert!(!p.hardware_requested());
}

fn paused(p: &mut Player, c: &mut WindowCanvas) {
    p.playing = false;
    p.seek(6.);
    protected(p);
    p.ui.menu = Some(Menu::Video);
    p.action(Action::Card, c).unwrap();
    protected(p);
    p.action(Action::Card, c).unwrap();
    let id = ask(p, c);
    p.action(Action::Consent(id, false), c).unwrap();
    // Simulate an audio device restart before opening completes.
    p.seek_quietly();
    p.wait_ready();
    assert!(!p.playing);
    assert_eq!(p.pos, 6.);
    assert!(!p.media.as_ref().unwrap().isolated());
    assert!(p.decoder_status().contains("This file"));
    let preview = engine::for_preview(&p.list[0]).unwrap();
    assert!(preview.isolated());
    p.action(Action::Decode, c).unwrap();
    assert!(p.media.is_none());
    protected(p);
    assert_eq!(p.pos, 6.);
    assert!(!p.playing);
}

fn queue(p: &mut Player, c: &mut WindowCanvas) {
    let stale = ask(p, c);
    p.load(1);
    p.action(Action::Consent(stale, true), c).unwrap();
    protected(p);
    approve(p, c, false);
    p.load(0);
    protected(p);
    // Change policy while an audio track is being reopened.
    p.reopen_video(p.list[0].clone(), 0);
    approve(p, c, true);
    p.load(1);
    p.wait_ready();
    assert!(!p.media.as_ref().unwrap().isolated());
    assert!(p.decoder_status().contains("This session"));
    p.load(0);
    p.ui.menu = Some(Menu::Video);
    p.action(Action::Decode, c).unwrap();
    protected(p);
    assert!(!p.decoder_on());
}

fn scan(p: &mut Player, c: &mut WindowCanvas) {
    approve(p, c, true);
    p.ui.menu = Some(Menu::Files);
    p.action(Action::Scan, c).unwrap();
    assert!(crate::antivirus::enabled());
    assert!(isolated::required(true));
    assert!(p.media.is_none() && p.loader.busy());
    assert!(!p.decoder_on());
    p.ui.menu = Some(Menu::Video);
    p.action(Action::Decode, c).unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Video));
    // Supersede the scan before accepting a result. This check also runs
    // on systems that have no antivirus scanner installed.
    p.ui.menu = Some(Menu::Files);
    p.action(Action::Scan, c).unwrap();
    assert!(!crate::antivirus::enabled());
    protected(p);
    assert!(!p.decoder_on());
}

#[test]
#[ignore = "requires BEAR_TEST_WORKER and exclusive SDL and scan state"]
fn menu_switches_between_the_worker_and_foreground_decoder() {
    assert!(isolated::enabled());
    let ctx = sdl2::init().unwrap();
    let mut p = crate::tests::player(&ctx);
    let window = ctx
        .video()
        .unwrap()
        .window("Isolation", 640, 360)
        .hidden()
        .build()
        .unwrap();
    let mut c = window.into_canvas().software().build().unwrap();
    let dir = tempfile::tempdir().unwrap();
    view::seek::clips(dir.path());
    p.list = ["a.y4m", "b.y4m"].map(|f| dir.path().join(f)).to_vec();
    p.load(0);
    protected(&mut p);
    paused(&mut p, &mut c);
    queue(&mut p, &mut c);
    scan(&mut p, &mut c);
}
