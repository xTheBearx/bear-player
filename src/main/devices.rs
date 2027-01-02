//! Exercise player-level device loss and recovery with SDL's dummy driver.
use crate::{Player, output::Output};
use sdl2::Sdl;
use std::time::{Duration, Instant};

pub(super) fn exercise(p: &mut Player, ctx: &Sdl) {
    use sdl2::hint::{Hint, set_with_priority};
    let driver = |name| assert!(set_with_priority("SDL_AUDIODRIVER", name, &Hint::Override));
    // SDL looks for a driver only once nobody uses the last one.
    p.audio.detach_device();
    driver("none-such");
    p.audio = Output::start(ctx);
    assert!(p.audio.asleep() && !p.audio.lost() && p.audio.system().is_none());
    p.revive();
    assert!(p.audio.asleep());
    p.output(None, 2);
    assert!(p.audio.asleep() && p.msg.starts_with("Could not switch output"));

    play_silently(p);
    assert!(p.audio.silent() && p.audio.lost() && p.audio.system().is_none());
    driver("dummy");
    p.revive();
    assert!(!p.audio.silent() && !p.audio.lost());
    assert_eq!(p.pos, 0.3);
    play_on_device(p);
    recover_after_stall(p);
    reopen_after_pause(p);
}

fn play_silently(p: &mut Player) {
    // One second of a tone, as a WAV file.
    let mut wave = b"RIFF\xa4\xbb\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    wave.extend(24000u32.to_le_bytes());
    wave.extend(48000u32.to_le_bytes());
    wave.extend(b"\x02\0\x10\0data\x80\xbb\0\0");
    wave.extend((0..24000i32).flat_map(|i| ((i % 100 * 100) as i16).to_le_bytes()));
    p.media = bear_player::Media::decode(&wave).map(|m| crate::Playback::new(m).unwrap());
    p.speed = 1.;
    p.repeat = false;
    p.msg.clear();
    p.seek(0.);
    p.wait_ready();
    p.playing = true;
    let start = Instant::now();
    while p.pos < 0.5 {
        assert!(start.elapsed() < Duration::from_secs(5));
        p.tick(0.01).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(start.elapsed() >= Duration::from_millis(480));
    p.playing = false;
    p.tick(0.).unwrap();
    let left = p.audio.size();
    std::thread::sleep(Duration::from_millis(20));
    assert!(left > 0 && left == p.audio.size());
    p.seek(0.3);
    assert_eq!(p.audio.size(), 0);
}

fn play_on_device(p: &mut Player) {
    // One that works is left alone.
    p.playing = true;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1100) {
        p.tick(0.01).unwrap();
        std::thread::sleep(Duration::from_millis(5));
        if p.pos > 0.8 {
            p.seek(0.3)
        }
    }
    assert!(!p.audio.silent());
    p.seek(0.3);
}

fn recover_after_stall(p: &mut Player) {
    // It stops. The picture goes on, and later the sound comes back.
    p.playing = true;
    p.tick(0.01).unwrap();
    p.unstick();
    assert!(p.audio.silent() && !p.audio.due());
    let start = Instant::now();
    while p.pos < 0.5 {
        assert!(start.elapsed() < Duration::from_secs(5));
        p.tick(0.01).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
    p.audio.retry_now();
    p.tick(0.01).unwrap();
    assert!(!p.audio.silent() && p.pos >= 0.5);
    p.playing = false;
}

fn reopen_after_pause(p: &mut Player) {
    // A long pause closes the device, and playing opens it again.
    p.tick(0.).unwrap();
    assert!(!p.audio.tired());
    let (place, msg) = (p.pos, p.msg.clone());
    p.audio.expire_pause();
    p.tick(0.).unwrap();
    assert!(p.audio.asleep() && !p.audio.silent() && !p.audio.lost() && !p.audio.tired());
    p.revive();
    assert!(p.audio.asleep() && p.pos == place && p.msg == msg);
    p.playing = true;
    let start = Instant::now();
    while p.pos < place + 0.1 {
        assert!(start.elapsed() < Duration::from_secs(5));
        p.tick(0.01).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(p.audio.playing_on_device());
    switch_to_silent_video(p);
    p.playing = false;
    p.media = None;
}

fn switch_to_silent_video(p: &mut Player) {
    let audio = p.media.take();
    let data = b"YUV4MPEG2 W2 H1 Cmono F1:1\nFRAME\n\x10\xeb";
    p.media = bear_player::Media::decode(data).map(|m| crate::Playback::new(m).unwrap());
    p.seek(0.);
    p.wait_ready();
    p.tick(0.1).unwrap();
    assert!(p.audio.asleep() && !p.audio.lost());
    assert_eq!(p.pos, 0.1);
    p.media = audio;
    p.seek(0.);
    p.wait_ready();
    p.tick(0.).unwrap();
    assert!(p.audio.playing_on_device());
}
