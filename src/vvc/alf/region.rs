//! Split tree blocks at virtual boundaries and extend missing neighbours.
use super::super::filter::{Frame, Strip};

/// Samples with enough of their neighbourhood.
pub(super) struct Source<'a> {
    pub(super) d: &'a [u16],
    pub(super) at: usize,
    pub(super) stride: usize,
}
/// An area of the picture whose filters see the same limits.
#[derive(Clone, Copy)]
pub(super) struct Area {
    /// First sample and the one after the last.
    pub(super) x: [usize; 2],
    pub(super) y: [usize; 2],
    /// Limits across and down that replace samples beyond them.
    pub(super) closed: [[bool; 2]; 2],
    /// Corners before and behind that belong to other slices.
    pub(super) corner: [bool; 2],
}
/// Distance of a line from the line above which later rows are not needed,
/// as offsets of the filter's lines and the shift of the result.
pub(super) fn reach(y: usize, bound: usize) -> (usize, u32) {
    let d = if y >= bound { y - bound } else { bound - 1 - y };
    (d, if d == 0 { 10 } else { 7 })
}
/// Like `clamp`, whose check of the limits would prevent vectors.
#[inline(always)]
pub(super) fn bound(v: i16, k: i16) -> i16 {
    v.max(-k).min(k)
}
#[derive(Clone, Copy)]
pub(super) struct Region {
    pub(super) size: (usize, usize),
    pub(super) from: usize,
    pub(super) bound: usize,
    pub(super) depth: usize,
}
pub(super) fn limit(i: u8, depth: usize) -> i16 {
    (1i32 << (depth - [0, 3, 5, 7][i as usize & 3])).min(i16::MAX as i32) as i16
}

impl Frame<'_> {
    /// Split a tree block at virtual boundaries.
    pub(super) fn areas(&self, cx: usize, cy: usize) -> Vec<Area> {
        let cols = self.pic.ctbs;
        let rows = self.pic.slice.len() / cols;
        let block = cy * cols + cx;
        let size = 1 << self.s.ctb;
        let shut = |x: usize, y: usize| {
            // One tree block further to avoid negative places.
            (1..=cols).contains(&x)
                && (1..=rows).contains(&y)
                && !self.joined(block, (y - 1) * cols + x - 1, false)
        };
        let p = &self.pic.planes[0];
        let (x0, y0) = (cx * size, cy * size);
        let (x1, y1) = ((x0 + size).min(p.w), (y0 + size).min(p.h));
        let across = split(
            size,
            (x0, x1),
            &self.bounds[0],
            [shut(cx, cy + 1), shut(cx + 2, cy + 1)],
        );
        let down = split(
            size,
            (y0, y1),
            &self.bounds[1],
            [shut(cx + 1, cy), shut(cx + 1, cy + 2)],
        );
        let corner = self.slice_corners(cx, cy);
        combine(&across, &down, corner, (x0, y0, size))
    }
    fn slice_corners(&self, cx: usize, cy: usize) -> [bool; 2] {
        let cols = self.pic.ctbs;
        let rows = self.pic.slice.len() / cols;
        let block = cy * cols + cx;
        // Only slices may leave out a corner.
        let slices = &self.pic.slice;
        let other = |x: usize, y: usize| {
            !self.p.across_slices
                && (1..=cols).contains(&x)
                && (1..=rows).contains(&y)
                && slices[(y - 1) * cols + x - 1] != slices[block]
        };
        [other(cx, cy), other(cx + 2, cy + 2)]
    }
}
type Span = ([usize; 2], [bool; 2]);
fn split(size: usize, (at, end): (usize, usize), bounds: &[usize], outer: [bool; 2]) -> Vec<Span> {
    let mut list = vec![];
    let mut start = (at, outer[0] || bounds.contains(&at));
    for &b in bounds {
        if b > at && b < end {
            list.push(([start.0, b], [start.1, true]));
            start = (b, true)
        }
    }
    let last = outer[1] || bounds.contains(&(at + size));
    list.push(([start.0, end], [start.1, last]));
    list
}
fn combine(
    across: &[Span],
    down: &[Span],
    corner: [bool; 2],
    (x0, y0, size): (usize, usize, usize),
) -> Vec<Area> {
    let mut list = Vec::with_capacity(1);
    for &(y, dv) in down {
        for &(x, dh) in across {
            list.push(Area {
                x,
                y,
                closed: [dh, dv],
                corner: std::array::from_fn(|i| {
                    let at = (x0 + i * size, y0 + i * size);
                    corner[i] && (x[i], y[i]) == at && !dh[i] && !dv[i]
                }),
            })
        }
    }
    list
}

impl Area {
    pub(super) fn size(&self) -> (usize, usize) {
        (self.x[1] - self.x[0], self.y[1] - self.y[0])
    }
    fn extend(&self, out: &mut [u16], y: usize) {
        let (w, h) = self.size();
        let a = self;
        if a.closed[0][0] || a.corner[0] && y < M {
            let v = out[M];
            out[..M].fill(v)
        }
        if a.closed[0][1] || a.corner[1] && y >= M + h {
            let v = out[M + w - 1];
            out[M + w..].fill(v)
        }
    }
}
const M: usize = 4;
/// Samples of an area, or a copy with all that is beyond its limits replaced.
pub(super) fn source<'a>(strip: &'a Strip, patch: &'a mut Vec<u16>, a: Area) -> Source<'a> {
    let plain = a.closed == [[false; 2]; 2] && a.corner == [false; 2];
    if plain {
        return Source {
            d: &strip.data,
            at: strip.at(a.x[0], a.y[0]),
            stride: strip.stride,
        };
    }
    let (w, h) = (a.x[1] - a.x[0], a.y[1] - a.y[0]);
    let stride = w + 2 * M;
    patch.resize(stride * (h + 2 * M), 0);
    let start = strip.at(a.x[0], a.y[0]) - M * strip.stride - M;
    for (y, out) in patch.chunks_exact_mut(stride).enumerate() {
        let mut from = y;
        if a.closed[1][0] {
            from = from.max(M)
        }
        if a.closed[1][1] {
            from = from.min(M + h - 1)
        }
        out.copy_from_slice(&strip.data[start + from * strip.stride..][..stride]);
        a.extend(out, y);
    }
    Source {
        d: patch,
        at: M * stride + M,
        stride,
    }
}

#[test]
fn virtual_edges_close_adjacent_spans_without_extending_partial_blocks() {
    let parts = split(64, (64, 116), &[64, 80, 96], [false, true]);
    assert_eq!(
        parts,
        vec![
            ([64, 80], [true, true]),
            ([80, 96], [true, true]),
            ([96, 116], [true, true])
        ]
    );
}
