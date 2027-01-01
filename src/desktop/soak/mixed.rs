//! Exercise rapid replacement, sound changes and mixed playback over time.
use super::*;

use crate::engine::test_photos as photos;

fn queue(dir: &std::path::Path) -> Vec<PathBuf> {
    let items = ["film.y4m", "motion.webp", "still.webp", "music.wav"];
    let list = items.map(|name| dir.join(name));
    let mut film = b"YUV4MPEG2 W2 H2 F25:1 Cmono\n".to_vec();
    for i in 0..100 {
        film.extend_from_slice(b"FRAME\n");
        film.extend_from_slice(&[i; 4]);
    }
    fs::write(&list[0], film).unwrap();
    for i in [1, 2] {
        fs::write(&list[i], photos::fixture(items[i])).unwrap();
    }
    let mut wav = b"RIFF".to_vec();
    wav.extend_from_slice(&64036u32.to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend_from_slice(&8000u32.to_le_bytes());
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(b"\x02\0\x10\0data");
    wav.extend_from_slice(&64000u32.to_le_bytes());
    wav.resize(64044, 0);
    fs::write(&list[3], wav).unwrap();
    list.into()
}

fn rss() -> Option<u64> {
    let text = fs::read_to_string("/proc/self/status").ok()?;
    let row = text.lines().find(|s| s.starts_with("VmRSS:"))?;
    row.split_whitespace().nth(1)?.parse().ok()
}

fn rapid(p: &mut Player) {
    for i in 0..125 {
        p.start(i, false);
    }
    p.wait_ready();
    assert_eq!(p.idx, 0);
    assert!(p.media.as_ref().unwrap().source.video);
    for i in 0..125 {
        p.seek((i % 4) as f64);
    }
    p.wait_ready();
    assert_eq!(p.pos, 0.);
}

fn open(p: &mut Player, n: usize) {
    p.start(n, false);
    p.wait_ready();
    assert_eq!(p.idx, n);
    // The animation is shorter than one exercise interval. Repeat it
    // during the interval so only the harness advances the queue.
    p.repeat = !p.is_still();
    assert_eq!(p.is_still(), n == 2);
    if n == 0 {
        p.seek(1.);
        p.wait_ready();
    }
    if n == 3 {
        p.audio.hush();
        p.revive();
    }
}

fn record(p: &Player, rounds: usize, base: &mut Option<u64>) {
    let memory = rss();
    eprintln!("{rounds} · {memory:?} KiB · {}", p.report().join(" / "));
    if let Some(current) = memory
        && rounds >= 20
    {
        let first = base.get_or_insert(current);
        let limit = *first + 128 * 1024;
        assert!(current < limit, "resident memory grew by 128 MiB");
    }
}

fn present(
    p: &mut Player,
    c: &mut WindowCanvas,
    surface: &mut view::Surface,
    font: &Font,
) -> Result<(), String> {
    let n = p.idx;
    let time = Instant::now();
    while time.elapsed().as_millis() < 500 {
        let now = Instant::now();
        p.go_on(0.016);
        assert!(p.media.is_some(), "{}", p.msg);
        assert_eq!(p.idx, n);
        assert!(p.playing || p.is_still());
        view::present(surface, c, font, p)?;
        assert!(now.elapsed() < Duration::from_secs(3));
        pace(now);
    }
    Ok(())
}

#[test]
#[ignore = "eight hours by default, set BEAR_MIXED_SECONDS for a short run"]
fn mixed_media_stress() -> Result<(), String> {
    let (mut p, mut c, _ctx, font) = initialize()?;
    let dir = tempfile::tempdir().unwrap();
    p.list = queue(dir.path());
    rapid(&mut p);
    let creator = c.texture_creator();
    let mut surface = view::Surface::new(&creator);
    let seconds = std::env::var("BEAR_MIXED_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8 * 3600);
    let started = Instant::now();
    let mut rounds: usize = 0;
    let mut base = None;
    while started.elapsed().as_secs() < seconds || rounds < 4 {
        let n = rounds % 4;
        open(&mut p, n);
        present(&mut p, &mut c, &mut surface, &font)?;
        if rounds.is_multiple_of(20) {
            record(&p, rounds, &mut base);
        }
        rounds += 1;
    }
    eprintln!("{rounds} mixed openings in {:?}", started.elapsed());
    Ok(())
}
