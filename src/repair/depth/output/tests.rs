// Exercise the staging, cancellation and verification boundaries without
// relying on a particular system disk capacity or filesystem permissions.
use super::*;
use crate::{codec_tests::fixture, hevc::probe::Plan};
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Source {
    bytes: Cursor<Vec<u8>>,
    reads: Arc<AtomicUsize>,
}

impl Read for Source {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.bytes.read(buf)
    }
}

impl Seek for Source {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.bytes.seek(pos)
    }
}

fn config(depth: usize) -> Vec<u8> {
    let plan = Plan {
        depth,
        size: [320, 192],
        crop: [0, 12],
        ctb: 5,
        min: 4,
        sao: false,
        hiding: false,
        qdepth: Some(0),
        sync: true,
        ..Plan::default()
    };
    boxes::hevc(&plan.sets(), depth).unwrap()
}

fn fixture_track() -> (Vec<u8>, Part) {
    let text = include_str!("../../../../tests/fixtures/ultrafast-10.hevc.b64");
    let data = fixture(text);
    let units = crate::hevc::units(&data);
    let key = units.into_iter().find(|n| n.first() == Some(&40)).unwrap();
    let mut track = Track::new(Codec::Hevc, "");
    track.private = config(10);
    track.size = [320, 180];
    track.fps = 25.;
    let mut bytes = vec![];
    for i in 0..3 {
        // Wider than the read-ahead window, so a second pass is observable.
        let offset = i * 65536;
        bytes.resize(offset, 0);
        bytes.extend((key.len() as u32).to_be_bytes());
        bytes.extend(key);
        let time = i as f64 / 25.;
        let mut p = Packet::new(offset as u64, key.len() + 4, time);
        p.key = true;
        p.length = 0.04;
        track.packets.push(p);
    }
    let mut part = guess::plain(track, Kind::Fixed(1), 0.04);
    part.model = guess::model(&part).unwrap();
    (bytes, part)
}

fn prepare<'a>(
    out: &'a Path,
    report: &'a (dyn Fn(String) + Sync),
) -> (Job<'a>, Part, Arc<AtomicUsize>) {
    let (bytes, part) = fixture_track();
    let reads = Arc::new(AtomicUsize::new(0));
    let source = Source {
        bytes: Cursor::new(bytes),
        reads: reads.clone(),
    };
    let mut job = Job {
        path: Path::new("input.mp4"),
        out,
        input: Input::new(Box::new(source)).unwrap(),
        map: Map::default(),
        depth: State::new(RepairDepth::Both),
        report,
    };
    job.depth.other = Some((8, config(8)));
    (job, part, reads)
}

#[test]
fn two_verified_copies_read_each_packet_once() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("main.mp4");
    let (mut job, part, reads) = prepare(&out, &|_| {});
    job.save_movie(&boxes::movie(), &mut [part], &out).unwrap();
    assert_eq!(reads.load(Ordering::Relaxed), 3);
    let stats = job.depth.stats.unwrap();
    assert_eq!(stats.bit_depth, Some(10));
    assert_eq!(stats.alternate_depth, Some(8));
    assert_eq!(stats.verified_copies, 2);
    assert_eq!(stats.video_packets, 3);
    assert_eq!(stats.checked_pictures, 6);
    assert_eq!(stats.video_size, Some([320, 180]));
    assert!(stats.summary().contains("6 HEVC key pictures"));
    assert!(out.is_file() && sibling(&out, 8, 1).is_file());
}

#[test]
fn wrong_second_depth_prevents_publication_of_either_file() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("main.mp4");
    let (mut job, part, _) = prepare(&out, &|_| {});
    job.depth.other = Some((8, config(10)));
    let err = job.save_movie(&boxes::movie(), &mut [part], &out);
    assert!(err.unwrap_err().contains("bit depth"));
    assert!(job.depth.stop());
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}

#[test]
fn cancellation_during_output_removes_both_staged_files() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("main.mp4");
    for phase in ["Writing", "Checking"] {
        let cancel = Arc::new(AtomicBool::new(false));
        let report = |s: String| {
            if s.starts_with(phase) {
                cancel.store(true, Ordering::Relaxed);
            }
        };
        let (mut job, part, _) = prepare(&out, &report);
        let result = index::interruptible(cancel.clone(), || {
            job.save_movie(&boxes::movie(), &mut [part], &out)
        });
        assert!(cancel.load(Ordering::Relaxed));
        assert!(result.is_err());
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }
}

#[test]
fn staging_failure_is_terminal_and_identifies_the_destination() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("missing").join("main.mp4");
    let (mut job, part, _) = prepare(&out, &|_| {});
    let result = job.save_movie(&boxes::movie(), &mut [part], &out);
    assert!(result.unwrap_err().contains("main.mp4"));
    assert!(job.depth.stop());
}

#[test]
fn a_failed_input_read_cannot_be_reported_as_success() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("main.mp4");
    let (mut job, mut part, _) = prepare(&out, &|_| {});
    part.track.packets[1].pos = 1 << 24;
    let result = job.save_movie(&boxes::movie(), &mut [part], &out);
    assert!(result.unwrap_err().contains("cannot be read"));
    assert!(job.depth.stop());
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}
