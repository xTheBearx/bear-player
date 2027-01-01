//! Exercise audio delay, pause, crossfades and live track changes.
use crate::{
    Player,
    desktop::{Action, view},
};
use bear_player::font::Font;
use sdl2::{keyboard::Keycode as K, render::WindowCanvas};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) fn run(p: &mut Player, c: &mut WindowCanvas, f: &Font, dir: &Path) {
    let wave = song(dir);
    p.ingest(vec![wave.clone()], true);
    p.wait_ready();
    assert_eq!(
        p.media.as_ref().unwrap().output.art.as_ref().unwrap().data,
        [10, 20, 30]
    );
    view::draw(c, f, p).unwrap();
    p.wait_ready();

    delays_and_pause(p);
    transitions(p, wave);
    switch_tracks(p, c);
}

fn song(dir: &Path) -> PathBuf {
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

    wave
}

fn delays_and_pause(p: &mut Player) {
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
}

fn transitions(p: &mut Player, wave: PathBuf) {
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
        let frame = p.media.as_ref().unwrap().output.frames[0].clone();
        p.action(Action::Audio(1), c).unwrap();
        p.wait_ready();
        assert_eq!(p.ui.audio_index, 1);
        p.action(Action::Subtitle(0), c).unwrap();
        assert_eq!(p.cues[0].2.trim(), "Bear test");
        assert!(!p.playing);
        assert_eq!(p.pos, 0.32);
        p.wait_ready();
        assert!(p.media.as_ref().unwrap().output.frames[0] == frame);
        p.key(K::Space);
        p.tick(0.04).unwrap();
        assert!(p.head > 0.32);
        p.seek(0.04);
        p.wait_ready();
        p.clear();
    }
}
