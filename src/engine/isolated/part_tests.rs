//! Check partial worker playback while the index grows.

use super::*;
// Another process begins with a part of the film, and tells the rest even
// when no picture is wanted.
#[test]
#[ignore = "requires BEAR_TEST_WORKER, and a film from tests/quick.py"]
fn worker_starts_by_a_part() {
    assert!(enabled());
    let path = PathBuf::from(std::env::var_os("BEAR_FILM").unwrap());
    let mut whole = Media::playback(&path).unwrap();
    let film = whole.timeline.clone();
    let (fps, end) = (whole.fps, whole.duration());
    let report = Mutex::default();
    let job = Request {
        slide: 5.,
        cancel: Arc::default(),
        path: path.clone(),
        track: 0,
        reply: mpsc::channel().0,
    };
    let mut m = load(&job, &report, true).unwrap();
    assert!(m.facts.is_some(), "not opened by a part");
    assert!((m.duration() - end).abs() < 0.2);
    let first = report.into_inner().unwrap().unwrap();
    assert_eq!(first.get("Video", "Pictures"), None);
    let mut play = |m: &mut Playback, from: f64, n: usize| {
        let begin = film.frame(from, fps);
        m.seek(film.start(begin, fps));
        for real in begin..begin + n {
            // A little later, as times may be rounded.
            let time = film.start(real, fps) + 1e-4;
            let start = Instant::now();
            while !m.poll(time).unwrap() {
                assert!(start.elapsed() < Duration::from_secs(20));
                std::thread::sleep(Duration::from_millis(1))
            }
            whole.prepare(real).unwrap();
            assert!(m.frames[0] == whole.frames[0], "picture {real} from {from}");
            let i = (time * m.rate as f64) as usize;
            let (a, b) = (m.sample(i).unwrap(), whole.sample(i).unwrap());
            assert!((a[0] - b[0]).abs() < 0.05, "sound at {real} from {from}");
            let all = whole.full(i).unwrap_or(front(b));
            for (a, b) in m.channels(i, true).unwrap().iter().zip(all) {
                assert!((a - b).abs() < 0.05, "channels at {real} from {from}")
            }
        }
    };
    for from in [0., end * 0.7, end * 0.3, 0.] {
        play(&mut m, from, 60)
    }
    // Paused: the queue is full and nothing more is taken from it.
    let start = Instant::now();
    let facts = loop {
        if let Some(f) = m.learn() {
            break f;
        }
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5))
    };
    let folder = path.parent().unwrap();
    assert_eq!(facts.details.get("File", "Folder"), folder.to_str());
    // Films in ASF files are not counted.
    let counted = path.extension().is_none_or(|e| e != "wmv");
    assert!(!counted || facts.details.get("Video", "Pictures").is_some());
    assert_eq!(m.duration(), end);
    // The timeline of the whole file arrives with the next part.
    for from in [1., end * 0.8, end * 0.5] {
        play(&mut m, from, 60)
    }
    assert_eq!(m.timeline.duration(0, fps), film.duration(0, fps));
    // Readers of single pictures leave the rest alone.
    let mut m = load(&job, &Mutex::default(), false).unwrap();
    assert!(m.facts.is_none());
    play(&mut m, end * 0.6, 3);
}
