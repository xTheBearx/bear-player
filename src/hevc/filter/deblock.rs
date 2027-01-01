//! Deblocking edge geometry and chroma sample updates.

pub(super) struct Edge {
    pub(super) at: usize,
    pub(super) across: usize,
    pub(super) along: usize,
    pub(super) tc: i32,
    pub(super) max: i32,
    pub(super) exact: [bool; 2],
}

pub(super) fn chroma(d: &mut [u16], edge: Edge, lines: usize) {
    let Edge {
        at,
        across: a,
        along: b,
        tc,
        max,
        exact,
    } = edge;
    for line in 0..lines {
        let i = at + line * b;
        let [p1, p0, q0, q1] = [i - 2 * a, i - a, i, i + a].map(|i| d[i] as i32);
        let delta = ((((q0 - p0) << 2) + p1 - q1 + 4) >> 3).clamp(-tc, tc);
        if !exact[0] {
            d[i - a] = (p0 + delta).clamp(0, max) as u16
        }
        if !exact[1] {
            d[i] = (q0 - delta).clamp(0, max) as u16
        }
    }
}

#[test]
fn chroma_respects_exact_samples_across_a_vertical_edge() {
    let mut values = [10, 10, 30, 30, 20, 20, 40, 40];
    let edge = Edge {
        at: 2,
        across: 1,
        along: 4,
        tc: 3,
        max: 255,
        exact: [true, false],
    };
    chroma(&mut values, edge, 2);
    assert_eq!(values, [10, 10, 27, 30, 20, 20, 37, 40]);
}
