//! Directional prediction, smoothing and interpolating reference edges.
use super::*;

/// Smooth and upsample the neighbours used by an angle, reporting which of
/// them were upsampled.
pub(super) fn filter_edges(
    edges: &mut Edges,
    p: Place,
    angle: i32,
    (smooth, depth): (bool, usize),
) -> [bool; 2] {
    let (top, side) = (&mut edges.top, &mut edges.side);
    let (w, h) = (p.w, p.h);
    if angle > 90 && angle < 180 && w + h >= 24 {
        let s = side[AT] as u32 * 5 + top[AT - 1] as u32 * 6 + top[AT] as u32 * 5;
        top[AT - 1] = ((s + 8) >> 4) as u16;
        side[AT - 1] = top[AT - 1];
    }

    let extra_top = if angle < 90 { h } else { 0 };
    let extra_side = if angle > 180 { w } else { 0 };
    let setup = EdgeFilter {
        size: w + h,
        smooth,
        depth,
    };
    [
        setup.apply(top, p.above, (w, extra_top, edges.max[0]), angle - 90),
        setup.apply(side, p.left, (h, extra_side, edges.max[1]), angle - 180),
    ]
}
struct EdgeFilter {
    size: usize,
    smooth: bool,
    depth: usize,
}
impl EdgeFilter {
    fn apply(
        &self,
        edge: &mut Border,
        have: bool,
        (own, other, max): (usize, usize, usize),
        turn: i32,
    ) -> bool {
        let Self {
            size,
            smooth,
            depth,
        } = *self;
        let d = turn.unsigned_abs() as usize;
        if have {
            let n = own.min(max) + other + 1;
            smooth_edge(&mut edge[AT - 1..AT - 1 + n], strength(size, smooth, d));
        }
        let up = d > 0 && d < 40 && size <= if smooth { 8 } else { 16 };
        if up {
            upsample(edge, own + other, (1 << depth) - 1);
        }

        up
    }
}
fn strength(size: usize, smooth: bool, d: usize) -> usize {
    // Thresholds of strengths 1, 2 and 3.
    const NO: usize = 99;
    let t = match (smooth, size) {
        (false, ..=8) => [56, NO, NO],
        (false, ..=16) => [40, NO, NO],
        (false, ..=24) => [8, 16, 32],
        (false, ..=32) => [0, 4, 32],
        (true, ..=8) => [40, 64, NO],
        (true, ..=16) => [20, 48, NO],
        (true, ..=24) => [NO, NO, 4],
        _ => [0, 0, 0],
    };
    t.iter().rposition(|&v| d >= v).map_or(0, |i| i + 1)
}
fn smooth_edge(edge: &mut [u16], strength: usize) {
    if strength == 0 {
        return;
    }
    let kernel = [[0, 4, 8, 4, 0], [0, 5, 6, 5, 0], [2, 4, 4, 4, 2]][strength - 1];
    let n = edge.len();
    let mut old = [0u16; 136];
    old[2..2 + n].copy_from_slice(edge);
    old[..2].fill(edge[0]);
    old[2 + n..4 + n].fill(edge[n - 1]);
    for (v, near) in edge.iter_mut().zip(old.windows(5)).skip(1) {
        let s: u32 = near.iter().zip(kernel).map(|(&a, k)| a as u32 * k).sum();
        *v = ((s + 8) >> 4) as u16;
    }
}
fn upsample(edge: &mut Border, n: usize, max: i32) {
    let mut dup = [0i32; 20];
    for (d, v) in dup[1..n + 2].iter_mut().zip(&edge[AT - 1..]) {
        *d = *v as i32;
    }
    dup[0] = dup[1];
    dup[n + 2] = dup[n + 1];
    edge[AT - 2] = dup[0] as u16;
    for i in 0..n {
        let s = 9 * (dup[i + 1] + dup[i + 2]) - dup[i] - dup[i + 3];
        edge[AT + 2 * i - 1] = ((s + 8) >> 4).clamp(0, max) as u16;
        edge[AT + 2 * i] = dup[i + 2] as u16;
    }
}
pub(super) fn angular(
    (out, stride): Output<'_>,
    [w, h]: [usize; 2],
    edges: &mut Edges,
    (angle, up): (i32, [bool; 2]),
) {
    let (top, side) = (&mut edges.top, &mut edges.side);
    let slope = |a: i32| DR_INTRA_DERIVATIVE[a as usize] as i32;
    if angle < 90 {
        let end = AT + ((w + h - 1) << up[0] as usize);
        let last = top[end];
        top[end..].fill(last);
        slant(out, stride, w, h, &top[AT..], slope(angle), up[0]);
    } else if angle > 180 {
        let end = AT + ((w + h - 1) << up[1] as usize);
        let last = side[end];
        side[end..].fill(last);
        vertical((out, stride), [w, h], side, (slope(270 - angle), up[1]));
    } else {
        middle(
            out,
            stride,
            [w, h],
            top,
            side,
            [slope(180 - angle), slope(angle - 90)],
            up,
        );
    }
}

fn vertical(
    (out, stride): Output<'_>,
    [w, h]: [usize; 2],
    side: &Border,
    (slope, up): (i32, bool),
) {
    let mut turned = [0; 64 * 64];
    slant(&mut turned, 64, h, w, &side[AT..], slope, up);
    for (y, line) in out.chunks_mut(stride).take(h).enumerate() {
        for (v, column) in line[..w].iter_mut().zip(turned.as_chunks::<64>().0.iter()) {
            *v = column[y];
        }
    }
}
vectorized! {
    /// Project samples from one edge, each line further along it.
    fn slant(out: &mut [u16],
        stride: usize,
        w: usize, h: usize, edge: &[u16], step: i32, up: bool) {
        for (i, line) in out.chunks_mut(stride).take(h).enumerate() {
            let at = (i as i32 + 1) * step;
            let base = (at >> (6 - up as i32)) as usize;
            let shift = (((at << up as i32) >> 1) & 31) as u32;
            let mix = |a: u16, b: u16| {
                ((a as u32 * (32 - shift) + b as u32 * shift + 16) >> 5) as u16
            };
            let line = &mut line[..w];
            if up {
                let edge = &edge[base..][..2 * w];
                for (v, e) in line.iter_mut().zip(edge.as_chunks::<2>().0.iter()) {
                    *v = mix(e[0], e[1]);
                }
            } else {
                let edge = &edge[base..][..w + 1];
                for ((v, &a), &b) in line.iter_mut().zip(edge).zip(&edge[1..]) {
                    *v = mix(a, b);
                }
            }
        }
    }
    /// Angles between straight up and straight left, which use both edges.
    fn middle(
        out: &mut [u16], stride: usize, size: [usize; 2],
        top: &Border, side: &Border, slopes: [i32; 2], up: [bool; 2],
    ) {
        let [w, h] = size;
        let [dx, dy] = slopes;
        for (i, line) in out.chunks_mut(stride).take(h).enumerate() {
            let i = i as i32;
            let from = (i + 1) * dx;
            // First column whose projection lands on the upper edge.
            let first = (((from - 64) + 63) >> 6).clamp(0, w as i32) as usize;
            let u = up[1] as i32;
            for (j, v) in line[..first].iter_mut().enumerate() {
                let at = (i << 6) - (j as i32 + 1) * dy;
                let base = (AT as i32 + (at >> (6 - u))) as usize;
                let shift = (((at << u) >> 1) & 31) as u32;
                *v = ((side[base] as u32 * (32 - shift)
                    + side[base + 1] as u32 * shift + 16) >> 5) as u16;
            }
            if first == w {
                continue;
            }
            let u = up[0] as i32;
            let at = ((first as i32) << 6) - from;
            let base = (AT as i32 + (at >> (6 - u))) as usize;
            let shift = (((at << u) >> 1) & 31) as u32;
            let mix = |a: u16, b: u16| {
                ((a as u32 * (32 - shift) + b as u32 * shift + 16) >> 5) as u16
            };
            let line = &mut line[first..w];
            if up[0] {
                for (v, e) in line.iter_mut().zip(top[base..].as_chunks::<2>().0.iter()) {
                    *v = mix(e[0], e[1]);
                }
            } else {
                for ((v, &a), &b) in line.iter_mut().zip(&top[base..]).zip(&top[base + 1..]) {
                    *v = mix(a, b);
                }
            }
        }
    }
}

#[test]
fn centre_direction_keeps_both_sides_of_constant_edge() {
    let edge = [77; 352];
    let mut out = [0; 20];
    middle(&mut out, 5, [4, 4], &edge, &edge, [64, 64], [false; 2]);
    for row in out.as_chunks::<5>().0 {
        assert_eq!(*row, [77, 77, 77, 77, 0]);
    }
}
