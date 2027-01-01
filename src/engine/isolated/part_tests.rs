//! Check partial worker playback while the index grows.

use super::{enabled, load};
use crate::engine::state::{Playback, Request};
use bear_player::{Facts, Media, surround::front};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

// Another process begins with a part of the film, and tells the rest even
// when no picture is wanted.
#[test]
#[ignore = "requires BEAR_TEST_WORKER, and a film from tests/quick.py"]
fn worker_starts_by_a_part() {
    assert!(enabled());
    let path = PathBuf::from(std::env::var_os("BEAR_FILM").unwrap());
    let whole = Media::playback(&path).unwrap();
    let film = whole.timeline.clone();
    let (fps, end) = (whole.fps, whole.duration());

    let mut reference = Reference { film, fps, whole };
    let report = Mutex::default();
    let job = Request::preview(&path);
    let mut m = load(&job, &report, true).unwrap();
    assert!(m.metadata.facts.is_some(), "not opened by a part");
    assert!((m.duration() - end).abs() < 0.2);
    let first = report.into_inner().unwrap().unwrap();
    assert_eq!(first.get("Video", "Pictures"), None);
    for from in [0., end * 0.7, end * 0.3, 0.] {
        reference.play(&mut m, from, 60)
    }

    let _facts = paused(&mut m, &path, end);
    // The timeline of the whole file arrives with the next part.
    for from in [1., end * 0.8, end * 0.5] {
        reference.play(&mut m, from, 60)
    }
    assert_eq!(m.timeline.duration(0, fps), reference.film.duration(0, fps));
    // Readers of single pictures leave the rest alone.
    let mut m = load(&job, &Mutex::default(), false).unwrap();
    assert!(m.metadata.facts.is_none());
    reference.play(&mut m, end * 0.6, 3);
}

struct Reference {
    film: bear_player::Timeline,
    fps: f64,
    whole: Media,
}

impl Reference {
    fn play(&mut self, m: &mut Playback, from: f64, n: usize) {
        let Self { film, fps, whole } = self;
        let fps = *fps;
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
            let same = m.output.frames[0] == whole.frames[0];
            assert!(same, "picture {real} from {from}");
            let i = (time * m.source.rate as f64) as usize;
            let (a, b) = (m.sample(i).unwrap(), whole.sample(i).unwrap());
            assert!((a[0] - b[0]).abs() < 0.05, "sound at {real} from {from}");
            let all = whole.full(i).unwrap_or(front(b));
            for (a, b) in m.channels(i, true).unwrap().iter().zip(all) {
                assert!((a - b).abs() < 0.05, "channels at {real} from {from}")
            }
        }
    }
}

fn paused(m: &mut Playback, path: &Path, end: f64) -> Facts {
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

    facts
}
