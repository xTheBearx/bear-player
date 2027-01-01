//! Check the reconstructed HEVC parameter sets.

use super::*;

#[test]
fn plans_survive_their_sets() {
    let plan = Plan {
        size: [1920, 1088],
        crop: [0, 8],
        depth: 10,
        ctb: 5,
        qp: 22,
        refs: [3, 1],
        sets: vec![vec![1], vec![1, 3]],
        weight: [true, false],
        qdepth: None,
        filter: true,
        ..Plan::default()
    };
    let Parsed { s, p } = plan.parsed().unwrap();
    assert_eq!((s.window, s.depth), ([0, 0, 1920, 1080], [10, 10]));
    assert_eq!((s.ctb, s.min, s.max_t, s.bits), (5, 3, 5, 8));
    assert_eq!(
        s.sets[1].iter().map(|d| d.poc).collect::<Vec<_>>(),
        [-1, -3]
    );
    assert!(s.sao && s.temporal && s.smoothing && !s.amp);
    assert_eq!((p.qp, p.refs, p.weight), (22, [3, 1], [true, false]));
    assert!(p.sync && p.across && p.override_filter && !p.disable);
}
