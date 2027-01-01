//! Write and verify dense, moving Y4M files with per-frame index markers.
use super::display::{Check, Draw, advance, with_display};
use crate::Player;
use sdl2::keyboard::Keycode as K;
use std::{
    fs,
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};

struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) fn run() -> Check {
    let gb = std::env::var("BEAR_DENSE_GB")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(10);
    assert!(matches!(gb, 0 | 1 | 10 | 25));
    let (w, h) = (1920usize, 1080usize);
    let size = w * h * 3 / 2;
    let target = (gb * 1_000_000_000).max(128_000_000);
    let count = target.div_ceil(size);
    let path = std::env::temp_dir().join(format!("bear-dense-{}-{gb}.y4m", std::process::id()));
    let file = fs::File::create_new(&path).map_err(|e| e.to_string())?;
    let _guard = Cleanup(path.clone());

    let meta = write_movie(file, (w, h), count)?;
    assert!(meta.len() >= target as u64);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert!(meta.blocks() * 512 >= meta.len());
    }
    eprintln!("Dense movie {} bytes, {count} frames", meta.len());

    with_display(|p, draw| verify_dense_movie(p, draw, path, count))
}

fn write_movie(
    mut file: fs::File,
    (w, h): (usize, usize),
    count: usize,
) -> Result<fs::Metadata, String> {
    let size = w * h * 3 / 2;
    writeln!(file, "YUV4MPEG2 W{w} H{h} F50:1 C420").map_err(|e| e.to_string())?;
    let mut frame = vec![128; size];
    // Move a luminance ramp diagonally. Each frame also carries its index
    // in the first four pixels for seek and sequential presentation checks.
    for (i, pixel) in frame[..w * h].iter_mut().enumerate() {
        *pixel = 16 + ((i % w + i / w) % 220) as u8;
    }
    for i in 0..count {
        frame[..w * h].rotate_left(w + 1);
        for (k, pixel) in frame[..4].iter_mut().enumerate() {
            *pixel = 16 + ((i >> (4 * k)) & 15) as u8 * 12;
        }
        file.write_all(b"FRAME\n")
            .and_then(|_| file.write_all(&frame))
            .map_err(|e| e.to_string())?;
    }
    file.sync_all().map_err(|e| e.to_string())?;
    Ok(file.metadata().unwrap())
}

fn check(p: &Player, n: usize) {
    let m = p.media.as_ref().unwrap();
    assert_eq!(m.output.shown, Some(n));
    assert_eq!(m.stats.dropped, 0);
    for k in 0..4 {
        assert_eq!(
            m.output.frames[0][k * 3],
            ((((n >> (4 * k)) & 15) * 12 * 298 + 128) >> 8) as u8
        );
    }
}

fn pause(p: &mut Player) -> Check {
    p.key(K::Space);
    let t = p.pos;
    std::thread::sleep(Duration::from_millis(200));
    p.tick(0.2)?;
    assert_eq!(t, p.pos);
    p.key(K::Space);
    Ok(())
}

fn play(p: &mut Player, draw: &mut Draw<'_>, count: usize, start: Instant) -> Check {
    let mut previous = start;
    let mut expected = 0;
    while p.playing {
        let now = Instant::now();

        if !advance(p, &mut previous, now)? {
            break;
        }
        if p.media.as_ref().unwrap().output.shown == Some(expected) {
            check(p, expected);
            draw(p)?;
            expected += 1;
            if expected == count / 2 {
                pause(p)?;
                previous = Instant::now();
            }
        }
        if !p.ui.behind {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(start.elapsed().as_secs() < 1200);
    }
    assert_eq!(expected, count);

    Ok(())
}

fn verify_dense_movie(p: &mut Player, draw: &mut Draw<'_>, path: PathBuf, count: usize) -> Check {
    p.ingest(vec![path], true);
    p.wait_ready();
    let start = Instant::now();
    play(p, draw, count, start)?;
    for n in [count - 1, 0, count / 2, count - 4, 1] {
        p.seek(n as f64 / 50.);
        p.wait_ready();
        check(p, n);
        let t = p.pos;
        p.tick(0.2)?;
        assert_eq!(t, p.pos);
    }
    p.key(K::Space);
    p.tick(0.005)?;
    assert!(p.pos > 0.02);
    eprintln!(
        "Presented {count} frames in {:?}, pause, seek and resume passed",
        start.elapsed()
    );
    Ok(())
}
