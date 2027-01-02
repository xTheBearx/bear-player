//! Check partial movie naming and resuming pictures after gaps.

use super::*;

#[test]
fn names_of_partial_files() {
    assert_eq!(whole_name("a.mkv"), ("a.mkv", false));
    assert_eq!(whole_name("a.mkv.part"), ("a.mkv", true));
    assert_eq!(whole_name("b.mp4.crdownload"), ("b.mp4", true));
    assert_eq!(whole_name("c.avi.!qB"), ("c.avi", true));
}
fn track_with_reordered_pictures() -> Track {
    let mut t = Track::new(Codec::Avc, "");
    // Key, three pictures, key with a leading picture, one more.
    for (i, (time, key)) in [
        (0., true),
        (1., false),
        (2., false),
        (3., false),
        (5., true),
        (4., false),
        (6., false),
    ]
    .into_iter()
    .enumerate()
    {
        let mut p = demux::Packet::new(100 * i as u64, 100, time);
        p.key = key;
        t.packets.push(p)
    }
    t
}

#[test]
fn pictures_after_a_gap_wait_for_a_key() {
    let t = track_with_reordered_pictures();
    let clocks = times(&t, 1.);
    let mut holes = Holes::default();
    assert_eq!(lost(&t, &clocks, &holes), [false; 7]);
    holes.add(150..160);
    assert_eq!(
        lost(&t, &clocks, &holes),
        [false, true, true, true, false, true, false]
    );
    holes.add(0..1);
    assert_eq!(
        lost(&t, &clocks, &holes),
        [true, true, true, true, false, true, false]
    );
}

#[path = "../../tests/fixtures/mod.rs"]
mod fixtures;

fn flights(m: &Media) -> usize {
    let movie = m.movie.as_ref().unwrap();
    movie.video.as_ref().unwrap().flights.len()
}

#[test]
fn opening_lookahead_preserves_repeat_and_seek_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let name = "vp9-realtime.ivf";
    let path = dir.path().join(name);
    std::fs::write(&path, fixtures::fixture(name)).unwrap();
    let mut reference = Media::playback(&path).unwrap();
    let first = reference.frames.clone();
    reference.prepare(1).unwrap();
    let mut m = Media::playback(&path).unwrap();
    m.movie.as_mut().unwrap().video.as_mut().unwrap().crew = Crew::new(2);
    m.prepare(0).unwrap();
    assert_eq!(flights(&m), 0);
    m.enable_recovery();
    m.keep_planes(crate::Card::Fixed);
    m.prepare(0).unwrap();
    assert_eq!(flights(&m), 0);
    m.keep_planes(crate::Card::Nothing);
    m.prepare(0).unwrap();
    assert_eq!(flights(&m), 1);
    m.prepare(0).unwrap();
    assert_eq!(flights(&m), 1);
    assert!(m.frames == first);
    m.prepare(1).unwrap();
    assert!(m.frames == reference.frames);
    m.prepare(0).unwrap();
    assert!(m.frames == first);
    m.prepare(1).unwrap();
    assert!(m.frames == reference.frames);
}

#[test]
fn inspection_can_rebuild_a_cached_picture_without_changing_pixels() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["full.h264", "ultrafast-8.hevc"] {
        let path = dir.path().join(name);
        std::fs::write(&path, fixtures::fixture(name)).unwrap();
        for workers in [1, 2] {
            let mut m = Media::playback(&path).unwrap();
            m.movie.as_mut().unwrap().video.as_mut().unwrap().crew = Crew::new(workers);
            m.enable_recovery();
            m.prepare(0).unwrap();
            assert!(!m.info.as_ref().unwrap().blocks.is_empty());
            m.inspect_frames(false);
            assert!(!m.capture_info);
            for frame in [0, 1, 2, 1] {
                m.prepare(frame).unwrap();
                assert!(m.info.is_none());
            }
            let picture = m.frames.clone();
            m.inspect_frames(true);
            m.prepare(1).unwrap();
            assert!(m.frames == picture);
            let info = m.info.as_ref().unwrap();
            assert_eq!(info.kind, "B");
            assert!(info.bytes > 0 && !info.blocks.is_empty());
        }
    }
}
