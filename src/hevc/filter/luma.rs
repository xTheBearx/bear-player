//! HEVC luma filtering with independent protection for exact samples.
use super::deblock::Edge;

struct Strength {
    strong: bool,
    more_p: bool,
    more_q: bool,
}

fn strength(d: &[u16], edge: &Edge, beta: i32) -> Option<Strength> {
    let (at, a, b, tc) = (edge.at, edge.across, edge.along, edge.tc);
    let v = |d: &[u16], line: usize, i: isize| {
        d[(at + line * b).wrapping_add_signed(i * a as isize)] as i32
    };
    let second = |i: isize, line: usize| {
        let s = if i < 0 { -1 } else { 1 };
        (v(d, line, i + 2 * s) - 2 * v(d, line, i + s) + v(d, line, i)).abs()
    };
    let (p0, p3, q0, q3) = (second(-1, 0), second(-1, 3), second(0, 0), second(0, 3));
    if p0 + p3 + q0 + q3 >= beta {
        return None;
    }
    let flat = |line: usize, sum: i32| {
        2 * sum < beta >> 2
            && (v(d, line, -4) - v(d, line, -1)).abs() + (v(d, line, 0) - v(d, line, 3)).abs()
                < beta >> 3
            && (v(d, line, -1) - v(d, line, 0)).abs() < (5 * tc + 1) >> 1
    };
    let strong = flat(0, p0 + q0) && flat(3, p3 + q3);
    let side = (beta + (beta >> 1)) >> 3;
    let (more_p, more_q) = (p0 + p3 < side, q0 + q3 < side);
    Some(Strength {
        strong,
        more_p,
        more_q,
    })
}

/// Four lines across a luma edge. `a` steps over the edge, `b` along it.
pub(super) fn luma(d: &mut [u16], edge: Edge, beta: i32) {
    let Some(strength) = strength(d, &edge, beta) else {
        return;
    };
    let Edge {
        at,
        across: a,
        along: b,
        exact,
        ..
    } = edge;
    for line in 0..4 {
        let start = at + line * b;
        let values = std::array::from_fn(|i| d[start + i * a - 4 * a] as i32);
        let set = |i: isize, v: i32| {
            if !exact[usize::from(i >= 0)] {
                d[start.wrapping_add_signed(i * a as isize)] = v as u16
            }
        };
        if strength.strong {
            strong(values, edge.tc, set);
        } else {
            normal(values, &edge, &strength, set);
        }
    }
}

fn strong([p3, p2, p1, p0, q0, q1, q2, q3]: [i32; 8], tc: i32, mut set: impl FnMut(isize, i32)) {
    let near = |v: i32, old: i32| v.clamp(old - 2 * tc, old + 2 * tc);
    set(-1, near((p2 + 2 * p1 + 2 * p0 + 2 * q0 + q1 + 4) >> 3, p0));
    set(-2, near((p2 + p1 + p0 + q0 + 2) >> 2, p1));
    set(-3, near((2 * p3 + 3 * p2 + p1 + p0 + q0 + 4) >> 3, p2));
    set(0, near((p1 + 2 * p0 + 2 * q0 + 2 * q1 + q2 + 4) >> 3, q0));
    set(1, near((p0 + q0 + q1 + q2 + 2) >> 2, q1));
    set(2, near((p0 + q0 + q1 + 3 * q2 + 2 * q3 + 4) >> 3, q2));
}

fn normal(
    [_, p2, p1, p0, q0, q1, q2, _]: [i32; 8],
    edge: &Edge,
    strength: &Strength,
    mut set: impl FnMut(isize, i32),
) {
    let (tc, max) = (edge.tc, edge.max);
    let delta = (9 * (q0 - p0) - 3 * (q1 - p1) + 8) >> 4;
    if delta.abs() >= 10 * tc {
        return;
    }
    let delta = delta.clamp(-tc, tc);
    set(-1, (p0 + delta).clamp(0, max));
    set(0, (q0 - delta).clamp(0, max));
    let half = tc >> 1;
    if strength.more_p {
        let e = ((((p2 + p0 + 1) >> 1) - p1 + delta) >> 1).clamp(-half, half);
        set(-2, (p1 + e).clamp(0, max))
    }
    if strength.more_q {
        let e = ((((q2 + q0 + 1) >> 1) - q1 - delta) >> 1).clamp(-half, half);
        set(1, (q1 + e).clamp(0, max))
    }
}
