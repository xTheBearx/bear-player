//! Compare isolated playback with the local decoder on Linux.

use super::*;

#[test]
#[ignore = "requires BEAR_TEST_WORKER pointing at the desktop executable"]
fn compressed_files_match_the_local_decoder() {
    assert!(enabled());
    let dir = tempfile::tempdir().unwrap();
    let mut kept = 0;
    for name in [
        "progressive.jpg",
        "mp42.mkv",
        "parts.mp4",
        "full.h264",
        "he.m4a",
    ] {
        let path = dir.path().join(name);
        fs::write(&path, fixtures::fixture(name)).unwrap();
        let mut reference = Media::playback(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let report = Mutex::default();
        let mut worker = load(
            &Request {
                slide: 5.,
                cancel: Arc::default(),
                path: path.clone(),
                track: 0,
                reply: mpsc::channel().0,
            },
            &report,
            true,
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        let details = report.into_inner().unwrap().unwrap();
        assert_eq!(details.get("File", "Folder"), dir.path().to_str());
        let start = Instant::now();
        while !worker.poll(0.).unwrap_or_else(|e| panic!("{name}: {e}")) {
            assert!(start.elapsed() < Duration::from_secs(20), "{name}");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            (worker.w, worker.h, worker.rate),
            (reference.w, reference.h, reference.rate),
            "{name}"
        );
        if worker.video {
            reference.prepare(0).unwrap();
            for card in [Card::Nothing, Card::Fixed, Card::Any] {
                worker.keep_planes(card);
                worker.seek(0.);
                while !worker.poll(0.).unwrap() {
                    assert!(start.elapsed() < Duration::from_secs(20), "{name}");
                    std::thread::sleep(Duration::from_millis(1));
                }
                if let Some(planes) = worker.planes {
                    assert!(planes.fits(card));
                    kept += 1
                }
                // Without a card what is there becomes RGB.
                worker.keep_planes(Card::Nothing);
                assert!(worker.frames[0] == reference.frames[0], "{name}");
            }
        }
        if worker.audio {
            assert_eq!(
                worker.sample(0),
                Some(reference.sample(0).unwrap()),
                "{name}"
            );
        }
    }
    assert!(kept > 1);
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
    for index in [0, 92, 15, 50, 99, 0] {
        let t = index as f64 / 25.;
        m.seek(t);
        let start = Instant::now();
        while !m.poll(t).unwrap() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
        assert_eq!(m.frames[0], expected.frames[index]);
    }
    drop(m);
    fs::write(&path, b"YUV4MPEG2 W4 H4").unwrap();
    assert!(super::super::for_preview(&path).is_err());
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
    let audio = dir.path().join("notes.wav");
    fs::write(&audio, &wave).unwrap();
    let mut m = super::super::for_preview(&audio).unwrap();
    let start = Instant::now();
    while !m.poll(0.).unwrap() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
    }
    assert_eq!(m.sample(1000), Some([1000. / 32768.; 2]));
    assert!(!m.video && m.audio);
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
            e.contains(if cancelled { "cancelled" } else { "time limit" }),
            "{e}"
        );
    }
}
