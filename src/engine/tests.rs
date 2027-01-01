//! Exercise seeking, stalled playback and live streams.

use super::*;
use crate::{Player, initialize};
use sdl2::keyboard::Keycode as K;

#[test]
fn random_seeks_supersede_prefetch() {
    let mut raw = b"YUV4MPEG2 W2 H2 F25:1 Cmono\n".to_vec();
    for y in 16..216u8 {
        raw.extend_from_slice(b"FRAME\n");
        raw.extend_from_slice(&[y; 4]);
    }
    let source = Media::decode(&raw).unwrap();
    let expected = source.frames.clone();
    let mut session = Playback::new(source).unwrap();
    let mut seed = 1337u32;
    let start = Instant::now();
    for _ in 0..2000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let index = seed as usize % 200;
        let t = index as f64 / 25.;
        session.seek(0.);
        session.seek(t);
        while !session.poll(t).unwrap() {
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::yield_now();
        }
        assert_eq!(session.output.frames[0], expected[index]);
        assert!(session.buffered() <= 6);
    }
}
#[test]
#[ignore = "loopback HTTPS server supplied by tests/network.py"]
fn live_segments() {
    let url = std::env::var_os("BEAR_HLS").unwrap();
    let file = std::env::var_os("BEAR_EXPECT").unwrap();
    let mut expected = Media::playback(std::path::Path::new(&file)).unwrap();
    let m = Media::playback_track(std::path::Path::new(&url), 0).unwrap();
    assert!(m.is_hls_live());
    let mut p = Playback::new(m).unwrap();
    let start = Instant::now();

    compare_segments(&mut p, &mut expected, start);
    while !p.end {
        p.poll(1.999).unwrap();
        assert!(start.elapsed().as_secs() < 20);
        std::thread::sleep(Duration::from_millis(2))
    }
    assert_eq!(p.stats.dropped, 0);
    assert!((p.duration() - 2.).abs() < 0.001);
    drop(p);
    settle()
}

fn compare_segments(p: &mut Playback, expected: &mut Media, start: Instant) {
    for i in 0..50 {
        let time = i as f64 / 25.;
        while !p.poll(time).unwrap() {
            assert!(start.elapsed().as_secs() < 20);
            std::thread::sleep(Duration::from_millis(2))
        }
        assert_eq!(p.output.shown, Some(i));
        expected.prepare(i).unwrap();
        assert!(
            p.output.frames[0] == expected.frames[0],
            "segment frame {i}"
        );
        assert!(p.sample(i * 1920).is_some());
        if i == 15 {
            p.seek(0.);
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(p.output.shown, Some(i))
        }
    }
}

#[test]
#[ignore = "local network server"]
fn cancel_hls() {
    let url = std::env::var_os("BEAR_HLS").unwrap();
    let (mut player, _canvas, _ctx, _font) = initialize().unwrap();
    player.list.push(url.into());
    player.start(0, false);
    for attempt in 0..2 {
        if attempt > 0 {
            player.key(K::Space);
        }
        player.wait_ready();
        let media = player.media.as_ref().unwrap();
        assert!(media.source.live && player.playing && !player.stopped);
        let flag = media._stop.0.clone();
        player.tick(0.01).unwrap();
        player.key(K::Space);
        assert!(!player.playing && player.media.is_some());
        assert!(!flag.load(Ordering::Relaxed));
        player.key(K::S);
        assert!(player.media.is_none() && player.stopped && !player.playing);
        assert_eq!(player.queued(), 0);
        let now = Instant::now();
        while Arc::strong_count(&flag) > 1 {
            assert!(now.elapsed().as_secs() < 4);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(flag.load(Ordering::Relaxed));
    }
}

#[test]
#[ignore = "loopback RTP sender from tests/network.py"]
fn video_rtp() {
    let addr = std::env::var_os("BEAR_RTP").unwrap();
    let file = std::env::var_os("BEAR_EXPECT").unwrap();
    let expected = Media::open(std::path::Path::new(&file)).unwrap();
    let m = Media::playback_track(std::path::Path::new(&addr), 0).unwrap();
    let mut p = Playback::new(m).unwrap();
    let offset = std::env::var("BEAR_DUAL")
        .unwrap_or_default()
        .parse::<i32>()
        .unwrap_or_default();
    let dual = offset != 0;
    assert!(p.source.video && p.source.live && p.source.audio == dual);
    let now = Instant::now();
    for (i, frame) in expected.frames.iter().enumerate() {
        while !p.poll(i as f64 / 25.).unwrap() {
            assert!(now.elapsed().as_secs() < 10);
            std::thread::sleep(Duration::from_millis(2))
        }
        assert_eq!(p.output.shown, Some(i));
        assert!(p.output.frames[0] == *frame, "RTP picture {i}");
        if dual {
            compare_rtp_audio(&p, i, offset);
        }
    }
    assert_eq!(p.stats.dropped, 0);
}

fn compare_rtp_audio(p: &Playback, i: usize, offset: i32) {
    assert_eq!(p.source.rate, 8000);
    for j in 0..320 {
        let at = i + usize::from(j >= 160) + usize::from(offset < 0);
        let value = at as f32 / 8.;
        assert_eq!(
            p.sample(i * 320 + j),
            Some([value; 2]),
            "audio at frame {i}, sample {j}"
        )
    }
}

/// The clock goes back a little when the sound at a new time is not there
/// yet. The picture and the sound before it do not come again.
#[test]
fn clock_steps_back_behind_a_picture() {
    let mut raw = b"YUV4MPEG2 W2 H2 F1:1 Cmono\n".to_vec();
    for y in 16..20u8 {
        raw.extend_from_slice(b"FRAME\n");
        raw.extend_from_slice(&[y; 4]);
    }
    let mut source = Media::decode(&raw).unwrap();
    source.rate = 192000;
    source.samples = vec![[0.5; 2]; 4 * 192000].into();
    let mut p = Playback::new(source).unwrap();
    let start = Instant::now();
    while !p.poll(0.).unwrap() {
        std::thread::sleep(Duration::from_millis(1))
    }
    let (mut time, mut refused) = (0., 0);
    while time < 3.7 {
        let next = time + 0.29;
        if p.poll(next).unwrap() {
            time = next
        } else {
            refused += 1;
            assert!(p.poll(time).unwrap(), "{time} is lost after {next}")
        }
        assert!(start.elapsed() < Duration::from_secs(5), "waits for {next}")
    }
    assert!(refused > 0)
}

/// A decoder that gives up costs a moment of the film and not the rest of it.
#[cfg(test)]
pub fn exercise(p: &mut Player) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("film.y4m");
    let mut film = b"YUV4MPEG2 W2 H2 F10:1 Cmono\n".to_vec();
    for i in 0..1200 {
        film.extend_from_slice(b"FRAME\n");
        film.extend_from_slice(&[i as u8; 4]);
    }
    std::fs::write(&path, film).unwrap();
    p.list = vec![path];
    p.start(0, false);
    p.wait_ready();
    p.seek(5.);
    retry_decoder(p);
    run_until(p, 5.5);
    fail_decoder(p);
    assert!(p.playing && p.msg.contains("damaged part"), "{}", p.msg);
    assert!((6.5..6.7).contains(&p.pos), "{}", p.pos);
    run_until(p, 8.);
    assert!(p.playing && p.pos >= 8.);

    exhaust_retries(p);
    p.list.clear();
    p.start(0, false)
}

fn run_until(p: &mut Player, until: f64) {
    let start = Instant::now();
    while p.playing && p.pos < until {
        p.go_on(0.02);
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{} {}",
            p.pos,
            p.msg
        );
        std::thread::sleep(Duration::from_millis(1))
    }
}

fn fail_decoder(p: &mut Player) {
    let m = p.media.as_mut().unwrap();
    m.seek(p.pos);
    m.end = false;
    (m.output.shown, m.failure) = (None, Some("Broken".into()));
    m.queue.clear();
    m.output.samples.clear();
    p.go_on(0.)
}

fn exhaust_retries(p: &mut Player) {
    // Nothing but failures from here on. The steps get longer, then it ends.
    let mut tries = 0;
    while p.playing {
        tries += 1;
        assert!(tries < 10);
        p.wait_ready();
        fail_decoder(p)
    }
    assert_eq!(
        (tries, p.msg.as_str(), p.media.is_some()),
        (6, "Decoder · Broken", false)
    );
}

/// Plays a file in real time while the program stumbles again and again, as
/// it does on a busy machine. Later the file comes late as well, as from a
/// disk that wakes up or over a network. The clock must keep running.
#[test]
#[ignore = "a file named by BEAR_PLAY, from tests/stumble.py"]
fn keeps_playing() {
    let file = std::env::var_os("BEAR_PLAY").unwrap();
    let (mut p, _canvas, _ctx, _font) = initialize().unwrap();
    p.list.push(file.into());
    p.start(0, false);
    p.wait_ready();
    let end = p.media.as_ref().unwrap().duration();
    p.repeat = true;
    let start = Instant::now();

    let (rounds, worst) = run_stalls(&mut p, start, end);
    println!(
        "{rounds} rounds of {end:.2} s, longest pause {worst:?} {}",
        p.msg
    )
}

fn run_stalls(p: &mut Player, start: Instant, end: f64) -> (u32, Duration) {
    let (mut last, mut moved) = (Instant::now(), Instant::now());
    let mut seed = 7u32;
    let (mut pos, mut worst) = (0., Duration::ZERO);
    let mut rounds = 0;
    let mut generation = None;
    while start.elapsed() < Duration::from_secs(14) {
        delay_stream(p, &mut generation, start);
        let now = Instant::now();
        p.go_on((now - last).as_secs_f64().min(0.1));
        assert!(p.playing, "stopped at {pos}: {}", p.msg);
        last = now;
        if p.pos != pos {
            rounds += u32::from(p.pos < pos);
            pos = p.pos;
            moved = now
        }
        worst = worst.max(moved.elapsed());
        assert!(
            moved.elapsed() < Duration::from_secs(4),
            "stands still at {pos} of {end}, shows {:?}",
            p.media.as_ref().and_then(|m| m.output.shown)
        );

        delay_player(&mut seed);
    }
    (rounds, worst)
}

fn delay_stream(p: &mut Player, generation: &mut Option<u64>, start: Instant) {
    if *generation != Some(p.ui.generation)
        && let Some(m) = &mut p.media
    {
        *generation = Some(p.ui.generation);
        let (tx, late) = std::sync::mpsc::sync_channel(1);
        let rx = std::mem::replace(&mut m.rx, late);
        std::thread::spawn(move || {
            let mut seed = 1u32;
            for chunk in rx {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                if start.elapsed() > Duration::from_secs(5) && seed >> 24 < 24 {
                    std::thread::sleep(Duration::from_millis(400))
                }
                if tx.send(chunk).is_err() {
                    break;
                }
            }
        });
    }
}

fn delay_player(seed: &mut u32) {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    let wait = match *seed >> 24 {
        0..12 => 90 + (*seed >> 8 & 255) as u64,
        12..40 => 40,
        _ => 4,
    };
    std::thread::sleep(Duration::from_millis(wait))
}

fn retry_decoder(p: &mut Player) {
    let error = Failure::Stopped("Worker connection closed".into());
    p.rescue(error.clone());
    assert_eq!(p.pos, 5.);
    p.wait_ready();
    p.go_on(0.);
    assert!(p.playing && p.ui.rescue.retry == Some(5.));
    p.rescue(error);
    assert!(!p.playing && !p.loader.busy());
    p.start(0, false);
    p.wait_ready();
    p.seek(5.);
}
