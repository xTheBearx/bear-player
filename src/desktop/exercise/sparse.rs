//! Seek across the four GiB boundary in sparse audio and video files.
use crate::Player;
use sdl2::keyboard::Keycode as K;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use std::io::{Seek, SeekFrom, Write};

pub(super) fn exercise(p: &mut Player, dir: &Path) {
    audio(p, dir);
    video(p, dir);
}

fn wave_file(dir: &Path) -> PathBuf {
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

    big
}

fn audio(p: &mut Player, dir: &Path) {
    let big = wave_file(dir);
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
    assert!(m.output.samples.len() <= 32768);
    p.key(K::Space);
    p.tick(0.1).unwrap();
    assert!(p.head > t);
    p.key(K::Space);
    p.seek(2.);
    p.tick(0.2).unwrap();
    assert_eq!(p.pos, 2.);
    p.clear();
}

// Exercise the real pause/seek loop with video frames on both
// sides of 2^32, without allocating four GiB on a CI runner.
fn movie_file(dir: &Path) -> (PathBuf, usize) {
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

    (movie, frame)
}

fn video(p: &mut Player, dir: &Path) {
    let (movie, frame) = movie_file(dir);
    p.ingest(vec![movie], true);
    p.wait_ready();
    p.key(K::Space);
    let t = frame as f64 / 25.;
    p.seek(t);
    p.wait_ready();
    p.tick(1.).unwrap();
    assert_eq!(p.pos, t);
    assert_eq!(p.media.as_ref().unwrap().output.frames, [vec![255; 6]]);
    p.key(K::Space);
    p.wait_ready();
    resume_one_frame(p);
    p.wait_ready();
    assert_eq!(p.media.as_ref().unwrap().output.frames, [vec![0; 6]]);
    p.seek(0.);
    p.wait_ready();
    p.clear()
}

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
