//! Compare isolated playback with the local decoder on Linux.

use super::{enabled, fixtures, load};
use crate::engine::state::{Playback, Request};
use crate::isolation::Session;
use bear_player::{Card, Media};
use std::{
    fs,
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::{Duration, Instant},
};

const COMPRESSED: [&str; 5] = [
    "progressive.jpg",
    "mp42.mkv",
    "parts.mp4",
    "full.h264",
    "he.m4a",
];

#[test]
#[ignore = "requires BEAR_TEST_WORKER pointing at the desktop executable"]
fn compressed_files_match_the_local_decoder() {
    assert!(enabled());
    let dir = tempfile::tempdir().unwrap();
    let mut kept = 0;
    for name in COMPRESSED {
        let path = dir.path().join(name);
        fs::write(&path, fixtures::fixture(name)).unwrap();
        let local = Media::playback(&path);
        let mut reference = local.unwrap_or_else(|e| panic!("{name}: {e}"));
        let report = Mutex::default();
        let open = load(&Request::preview(&path), &report, true);
        let mut worker = open.unwrap_or_else(|e| panic!("{name}: {e}"));
        let details = report.into_inner().unwrap().unwrap();
        assert_eq!(details.get("File", "Folder"), dir.path().to_str());

        let start = initial_poll(&mut worker, &reference, name);
        if worker.source.video {
            kept += compare_cards(&mut worker, &mut reference, name, start);
        }
        if worker.source.audio {
            assert_eq!(
                worker.sample(0),
                Some(reference.sample(0).unwrap()),
                "{name}"
            );
        }
    }
    assert!(kept > 1);
}

fn initial_poll(worker: &mut Playback, local: &Media, name: &str) -> Instant {
    let start = Instant::now();
    while !worker.poll(0.).unwrap_or_else(|e| panic!("{name}: {e}")) {
        assert!(start.elapsed() < Duration::from_secs(20), "{name}");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        (worker.source.w, worker.source.h, worker.source.rate),
        (local.w, local.h, local.rate),
        "{name}"
    );

    start
}

fn compare_cards(
    worker: &mut Playback,
    reference: &mut Media,
    name: &str,
    start: Instant,
) -> usize {
    let mut kept = 0;
    reference.prepare(0).unwrap();
    for card in [Card::Nothing, Card::Fixed, Card::Any] {
        worker.keep_planes(card);
        worker.seek(0.);
        while !worker.poll(0.).unwrap() {
            assert!(start.elapsed() < Duration::from_secs(20), "{name}");
            std::thread::sleep(Duration::from_millis(1));
        }
        if let Some(planes) = worker.output.planes {
            assert!(planes.fits(card));
            kept += 1
        }
        // Without a card what is there becomes RGB.
        worker.keep_planes(Card::Nothing);
        assert!(worker.output.frames[0] == reference.frames[0], "{name}");
    }

    kept
}

// Pass an absolute path to the built player. A test harness cannot
// supply its own executable because libtest replaces main.
#[test]
#[ignore = "requires BEAR_TEST_WORKER pointing at the desktop executable"]
fn worker_file_seek_error_and_recovery() {
    assert!(enabled());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("movie.y4m");
    let mut data = b"YUV4MPEG2 W4 H4 F25:1 Cmono\n".to_vec();
    for value in 16..=115u8 {
        data.extend_from_slice(b"FRAME\n");
        data.extend([value; 16]);
    }
    fs::write(&path, &data).unwrap();
    let mut m = super::super::for_preview(&path).unwrap();
    let expected = Media::decode(&data).unwrap();

    seek_frames(&mut m, &expected);
    drop(m);
    fs::write(&path, b"YUV4MPEG2 W4 H4").unwrap();
    assert!(super::super::for_preview(&path).is_err());

    let wave = wave_fixture();
    let audio = dir.path().join("notes.wav");
    fs::write(&audio, &wave).unwrap();
    let mut m = super::super::for_preview(&audio).unwrap();
    let start = Instant::now();
    while !m.poll(0.).unwrap() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
    }
    assert_eq!(m.sample(1000), Some([1000. / 32768.; 2]));
    assert!(!m.source.video && m.source.audio);
}

fn seek_frames(m: &mut Playback, expected: &Media) {
    for index in [0, 92, 15, 50, 99, 0] {
        let t = index as f64 / 25.;
        m.seek(t);
        let start = Instant::now();
        while !m.poll(t).unwrap() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
        assert_eq!(m.output.frames[0], expected.frames[index]);
    }
}

fn wave_fixture() -> Vec<u8> {
    let mut wave = b"RIFF".to_vec();
    let bytes = 8192u32 * 2;
    wave.extend((36 + bytes).to_le_bytes());
    wave.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wave.extend(48000u32.to_le_bytes());
    wave.extend(96000u32.to_le_bytes());
    wave.extend(b"\x02\0\x10\0data");
    wave.extend(bytes.to_le_bytes());
    for n in 0..8192i16 {
        wave.extend(n.to_le_bytes());
    }

    wave
}

#[test]
#[ignore = "requires BEAR_TEST_WORKER pointing at the desktop executable"]
fn worker_deadline_and_cancellation() {
    assert!(enabled());
    let input = fs::File::open(std::env::current_exe().unwrap()).unwrap();
    for cancelled in [false, true] {
        let mut s = Session::start(&input).unwrap();
        let start = Instant::now();
        let cancel = Arc::new(AtomicBool::new(cancelled));
        // With no open request, the child waits for the first command.
        let e = s
            .request(Duration::from_millis(250), &cancel, |_, r| {
                r.read_exact(&mut [0])
            })
            .unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(4));
        assert!(
            e.to_string()
                .contains(if cancelled { "cancelled" } else { "time limit" }),
            "{e}"
        );
    }
}

use crate::engine::test_photos as photos;

fn check_frame(m: &mut Playback, source: &Media, index: usize) {
    let t = source.timeline.start(index, source.fps);
    m.seek(t);
    assert!(m.output.photo.is_none());
    let start = Instant::now();
    while !m.poll(t).unwrap() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(m.output.shown, Some(index));
    assert_eq!(m.output.frames[0], source.frames[index]);
    assert_eq!(m.output.photo.as_ref(), source.photo_at(index));
}

const PHOTO_FIXTURES: [&str; 13] = [
    "still.webp",
    "bars.webp",
    "motion.webp",
    "bars.heic",
    "bars.avif",
    "motion.apng",
    "blend.apng",
    "deep.tiff",
    "deep.jxl",
    "sizes.ico",
    "still.tga",
    "deep.png",
    "right.jpg",
];

#[test]
#[ignore = "requires BEAR_TEST_WORKER pointing at the desktop executable"]
fn images_keep_precision_alpha_and_animation_in_the_worker() {
    assert!(enabled());
    let dir = tempfile::tempdir().unwrap();
    for name in PHOTO_FIXTURES {
        let path = dir.path().join(name);
        fs::write(&path, photos::fixture(name)).unwrap();
        let reference = Media::open(&path).unwrap();
        let playback = super::super::for_preview(&path);
        let mut worker = playback.unwrap_or_else(|e| panic!("{name}: {e}"));
        let count = reference.frames.len();
        assert_eq!(worker.source.still, count == 1, "{name}");
        let end = if worker.source.still {
            5.
        } else {
            reference.duration()
        };
        assert!((worker.duration() - end).abs() < 1e-9, "{name}");
        for index in (0..count).rev() {
            check_frame(&mut worker, &reference, index);
        }
    }
}

#[test]
#[ignore = "requires BEAR_TEST_WORKER pointing at the desktop executable"]
fn worker_seeks_a_streamed_animation_and_opens_an_icon_entry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("animation.gif");
    let mut gif = photos::fixture("clear.gif");
    gif[6..8].copy_from_slice(&1024u16.to_le_bytes());
    gif[8..10].copy_from_slice(&700u16.to_le_bytes());
    fs::write(&path, gif).unwrap();
    let reference = Media::open(&path).unwrap();
    let mut worker = super::super::for_preview(&path).unwrap();
    assert!(!worker.source.still);
    assert!(worker.is_streaming());
    for i in [0, 2, 1, 0] {
        check_frame(&mut worker, &reference, i);
    }
    drop(worker);

    let icon = dir.path().join("sizes.ico");
    fs::write(&icon, photos::fixture("sizes.ico")).unwrap();
    let mut request = Request::preview(&icon);
    request.page = Some(0);
    let mut worker = load(&request, &Mutex::default(), false).unwrap();
    assert!(worker.source.still);
    assert_eq!(worker.source.pages, (0, 2));
    let reference = Media::playback_page(&icon, 0).unwrap();
    check_frame(&mut worker, &reference, 0);
}

#[test]
#[ignore = "requires BEAR_TEST_WORKER pointing at the desktop executable"]
fn worker_region_keeps_original_dimensions_and_deep_samples() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("native.avif");
    fs::write(&path, photos::fixture("bars.avif")).unwrap();
    let rect = [8, 4, 12, 18];
    let mut request = Request::preview(&path);
    request.region = Some(rect);
    let mut worker = load(&request, &Mutex::default(), false).unwrap();
    assert!(worker.source.still);
    assert_eq!((worker.source.w, worker.source.h), (12, 18));
    assert_eq!(worker.source.photo_source, Some((64, 32)));
    let reference = Media::playback_region(&path, rect).unwrap();
    check_frame(&mut worker, &reference, 0);
}

#[test]
#[ignore = "requires BEAR_TEST_WORKER pointing at the desktop executable"]
fn worker_inspects_a_paused_picture_only_on_request() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("full.h264");
    fs::write(&path, fixtures::fixture("full.h264")).unwrap();
    let local = Media::playback(&path).unwrap();
    let mut m = load(&Request::preview(&path), &Mutex::default(), true).unwrap();
    initial_poll(&mut m, &local, "before");
    assert!(m.output.info.is_none());
    let pixels = m.output.frames[0].clone();
    for on in [true, false, true] {
        assert_eq!(m.inspect_frames(on), on);
        assert!(!m.inspect_frames(on));
        m.seek(0.);
        assert!(m.output.info.is_none());
        initial_poll(&mut m, &local, "refresh");
        assert_eq!(m.output.shown, Some(0));
        assert!(m.output.frames[0] == pixels);
        assert_eq!(m.output.info.is_some(), on);
        if let Some(info) = &m.output.info {
            assert_eq!(info.kind, "IDR");
            assert!(!info.blocks.is_empty());
        }
    }
}
