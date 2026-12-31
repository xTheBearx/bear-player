//! Group maps derived from a sequence in a decoded AVC fixture.
use super::*;

fn group_sequence() -> Sps {
    let b = &fixtures()[4];
    let mut sps = None;
    split(b, |nal| {
        if nal[0] & 31 == 7 {
            let mut data = vec![];
            read::unescape(&nal[1..], &mut data);
            sps = Sps::parse(&mut Reader::new(&data)).map(|v| v.1)
        }
    });
    let mut sps = sps.unwrap();
    (sps.cols, sps.rows, sps.frame_only) = (4, 3, true);
    sps
}

#[test]
fn group_maps() {
    let sps = group_sequence();
    let groups = |kind, reverse| params::Groups {
        count: 2,
        kind,
        runs: vec![3, 2],
        boxes: vec![(1, 6)],
        reverse,
        rate: 2,
        ids: vec![1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1],
    };
    for (kind, reverse, cycle, map) in [
        (0, false, 0, [0, 0, 0, 1, 1, 0, 0, 0, 1, 1, 0, 0]),
        (1, false, 0, [0, 1, 0, 1, 1, 0, 1, 0, 0, 1, 0, 1]),
        (2, false, 0, [1, 0, 0, 1, 1, 0, 0, 1, 1, 1, 1, 1]),
        // Box out from the middle, clockwise.
        (3, false, 2, [1, 0, 0, 1, 1, 0, 0, 1, 1, 1, 1, 1]),
        (4, false, 1, [0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]),
        (4, true, 1, [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0]),
        (5, false, 2, [0, 0, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1]),
        (6, false, 0, [1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1]),
    ] {
        let out = groups(kind, reverse).map(&sps, false, cycle);
        assert_eq!(out, map, "type {kind}")
    }
}
