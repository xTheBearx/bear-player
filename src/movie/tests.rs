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
