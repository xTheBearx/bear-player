// Deblocking and sample adaptive offset, H.265 8.7. Both run over rows of
// the finished picture, split between threads.
use super::*;
use std::ops::Range;
const BETA: [u8; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18,
    20, 22, 24, 26, 28, 30, 32, 34, 36, 38, 40, 42, 44, 46, 48, 50, 52, 54, 56, 58, 60, 62, 64,
];
const TC: [u8; 54] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 3,
    3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 9, 10, 11, 13, 14, 16, 18, 20, 22, 24,
];
/// Everything the filters read besides samples.
pub struct Map<'a> {
    pub s: &'a Sequence,
    pub p: &'a Parameters,
    pub pic: &'a Canvas,
}
impl Map<'_> {
    fn slice(&self, x: usize, y: usize) -> &SliceInfo {
        let i = self.pic.slice.all()[(y >> self.s.ctb) * self.pic.ctbs + (x >> self.s.ctb)];
        // Blocks missing from a damaged picture belong to no slice.
        let slices = &self.pic.slices;
        slices.get(i as usize).unwrap_or(&slices[0])
    }
    fn permits_edge(&self, (x, y): (usize, usize), (px, py): (usize, usize), down: bool) -> bool {
        let slice = self.slice(x, y);
        if slice.disabled {
            return false;
        }
        let pic = self.pic;
        let l = self.s.ctb;
        if (if down { y } else { x }) & ((1 << l) - 1) == 0 {
            let at = |x: usize, y: usize| (y >> l) * pic.ctbs + (x >> l);
            if !slice.across && self.slice(px, py).first != slice.first {
                return false;
            }
            if pic.tile[at(x, y)] != pic.tile[at(px, py)]
                && !self.p.tiles.as_ref().is_some_and(|t| t.across)
            {
                return false;
            }
        }
        true
    }

    /// Boundary strength between a cell and its left or upper neighbour.
    fn strength(&self, x: usize, y: usize, down: bool) -> usize {
        let pic = self.pic;
        let q = pic.cell(x, y);
        let (unit, part) = if down {
            (Canvas::UNITS << 1, Canvas::PARTS << 1)
        } else {
            (Canvas::UNITS, Canvas::PARTS)
        };
        let info = pic.info[q];
        if info & (unit | part) == 0 {
            return 0;
        }
        let (px, py, p) = if down {
            (x, y - 1, q - pic.cols)
        } else {
            (x - 1, y, q - 1)
        };
        if !self.permits_edge((x, y), (px, py), down) {
            return 0;
        }
        if (info | pic.info[p]) & Canvas::INTRA != 0 {
            return 2;
        }
        if info & unit != 0 && (info | pic.info[p]) & Canvas::CODED != 0 {
            return 1;
        }
        let slices = (self.slice(x, y), self.slice(px, py));
        self.motion_strength((p, q), slices)
    }

    fn motion_strength(
        &self,
        (p, q): (usize, usize),
        (slice, other): (&SliceInfo, &SliceInfo),
    ) -> usize {
        let pic = self.pic;
        let (a, b) = (pic.motion.all()[p], pic.motion.all()[q]);
        if a == b && std::ptr::eq(slice, other) {
            return 0;
        }
        usize::from(different(a, other, b, slice))
    }
}
fn far(a: Vector, b: Vector) -> bool {
    (a.x as i32 - b.x as i32).abs() >= 4 || (a.y as i32 - b.y as i32).abs() >= 4
}

fn different(a: Motion, sa: &SliceInfo, b: Motion, sb: &SliceInfo) -> bool {
    let poc = |m: Motion, s: &SliceInfo, i: usize| {
        (m.refs[i] >= 0).then(|| s.refs[i][m.refs[i] as usize & 15].0)
    };
    let (p, q) = (
        [poc(a, sa, 0), poc(a, sa, 1)],
        [poc(b, sb, 0), poc(b, sb, 1)],
    );
    let count = |v: &[Option<i32>; 2]| v.iter().flatten().count();
    if count(&p) != count(&q) {
        return true;
    }
    if count(&p) == 1 {
        let (i, j) = (p[0].is_none() as usize, q[0].is_none() as usize);
        return p[i] != q[j] || far(a.v[i], b.v[j]);
    }
    different_pairs(a, p, b, q)
}

fn different_pairs(a: Motion, p: [Option<i32>; 2], b: Motion, q: [Option<i32>; 2]) -> bool {
    let straight = p == q;
    let crossed = p[0] == q[1] && p[1] == q[0];
    let near = !far(a.v[0], b.v[0]) && !far(a.v[1], b.v[1]);
    let swapped = !far(a.v[0], b.v[1]) && !far(a.v[1], b.v[0]);
    match (straight, crossed) {
        (false, false) => true,
        (true, true) => !near && !swapped,
        (true, false) => !near,
        (false, true) => !swapped,
    }
}
struct Edge {
    at: usize,
    across: usize,
    along: usize,
    tc: i32,
    max: i32,
    exact: [bool; 2],
}

mod luma;
use luma::luma;

fn chroma(d: &mut [u16], edge: Edge, lines: usize) {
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
mod edges;
mod sao;
use sao::Samples;
/// Filter a whole picture.
pub fn apply(s: &Sequence, p: &Parameters, pic: &mut Canvas, spare: &mut Vec<Vec<u16>>) {
    let threads = if s.w * s.h < 1 << 18 {
        1
    } else {
        crate::pool::threads().min(8)
    };
    let mut planes = std::mem::take(&mut pic.planes);
    let map = Map { s, p, pic };
    let deblock = map.pic.slices.iter().any(|h| !h.disabled);
    for (c, plane) in planes.iter_mut().enumerate() {
        let dy = if c == 0 { 1 } else { s.sub().1 };
        let jobs = PlaneJobs {
            size: (1 << s.ctb) / dy,
            stride: plane.stride,
            threads,
            c,
        };
        jobs.filter(&map, plane, deblock, spare);
    }
    pic.planes = planes;
}

#[derive(Clone, Copy)]
struct PlaneJobs {
    size: usize,
    stride: usize,
    threads: usize,
    c: usize,
}

impl PlaneJobs {
    fn filter(
        self,
        map: &Map,
        plane: &mut Plane<Writer<u16>>,
        deblock: bool,
        spare: &mut Vec<Vec<u16>>,
    ) {
        if deblock {
            self.deblock(map, plane);
        }
        let Self {
            c, size, stride, ..
        } = self;
        if map.pic.sao.iter().any(|v| v[c].kind != 0) {
            let mut copy = spare.pop().unwrap_or_default();
            copy.clear();
            copy.extend_from_slice(plane.data.all());
            self.split(plane.data.from(0), 0, |row, part| {
                let lines = row..row + size;
                map.offset(
                    c,
                    row / size,
                    lines,
                    Samples::new((&copy, 0), (part, row), stride),
                )
            });
            spare.push(copy)
        }
    }
    fn deblock(self, map: &Map, plane: &mut Plane<Writer<u16>>) {
        let Self { c, stride, .. } = self;
        self.split(plane.data.from(0), 0, |row, part| {
            map.edges(c, false, part, (stride, row))
        });
        // Horizontal edges change three rows above and below them.
        self.split(plane.data.from(0), 4, |row, part| {
            map.edges(c, true, part, (stride, row))
        })
    }

    fn parts(self, data: &mut [u16], shift: usize) -> Vec<(usize, &mut [u16])> {
        let Self { size, stride, .. } = self;
        // The first part is longer by `shift` rows less than the others so that
        // boundaries fall between edges.
        let head = (size - shift) * stride;
        let head = head.min(data.len());
        let (first, rest) = data.split_at_mut(head);
        let mut parts = vec![(0, first)];
        for (i, part) in rest.chunks_mut(size * stride).enumerate() {
            parts.push(((i + 1) * size - shift, part))
        }
        parts
    }
    /// Run `work` over parts of a plane, each with its first row.
    fn split(self, data: &mut [u16], shift: usize, work: impl Fn(usize, &mut [u16]) + Sync) {
        let threads = self.threads;
        let parts = self.parts(data, shift);
        if threads < 2 || parts.len() < 2 {
            for (row, part) in parts {
                work(row, part)
            }
            return;
        }
        let mut groups: Vec<Vec<_>> = (0..threads).map(|_| vec![]).collect();
        for (i, part) in parts.into_iter().enumerate() {
            groups[i % threads].push(part)
        }
        std::thread::scope(|scope| {
            for group in groups {
                let work = &work;
                scope.spawn(move || {
                    for (row, part) in group {
                        work(row, part)
                    }
                });
            }
        })
    }
}

/// Filters the rows of a picture that are ready while others are decoded, and
/// hands them over to later pictures. Tree blocks below a row still need its
/// last line as it was before the filters, so these stay one row behind.
#[derive(Default)]
pub struct Trail {
    /// Blocks to decode in each row.
    left: Vec<u32>,
    /// Rows decoded and rows deblocked, from the top without a gap.
    ready: usize,
    smooth: usize,
    deblock: bool,
    offset: bool,
    /// Finished lines of each plane.
    done: [usize; 3],
    /// Deblocked lines around those that get their offsets, beginning with
    /// the last finished one.
    lines: [Vec<u16>; 3],
}
impl Trail {
    pub fn start(&mut self, pic: &Canvas, offset: bool) {
        self.left.clear();
        let rows = pic.slice.rows().len() / pic.ctbs;
        self.left.resize(rows, pic.ctbs as u32);
        self.ready = 0;
        self.smooth = 0;
        self.deblock = pic.slices.iter().any(|h| !h.disabled);
        self.offset = offset;
        self.done = [0; 3]
    }
    /// Every block has been decoded.
    pub fn complete(&self) -> bool {
        self.ready == self.left.len()
    }
    /// Note a decoded block. Returns whether rows became ready.
    pub fn step(&mut self, row: usize) -> bool {
        self.left[row] -= 1;
        let before = self.ready;
        while self.left.get(self.ready) == Some(&0) {
            self.ready += 1
        }
        self.ready > before
    }
    /// Filter and publish what the decoded rows allow.
    pub fn advance(&mut self, s: &Sequence, p: &Parameters, pic: &mut Canvas) {
        let ready = self.ready;
        let last = self.complete();
        let cells = (ready << s.ctb).min(s.h) / 4 * pic.cols;
        pic.motion.open(cells);
        pic.slice.open(ready * pic.ctbs);
        pic.image.rows.set(ready);
        let mut planes = std::mem::take(&mut pic.planes);
        let map = Map { s, p, pic };
        let smooth = if last { ready } else { ready - 1 };
        let mut lines = s.h;
        for (c, plane) in planes.iter_mut().enumerate() {
            lines = lines.min(self.advance_plane(&map, plane, c, (smooth, last)));
        }
        self.smooth = smooth;
        pic.planes = planes;
        pic.image.lines.set(lines)
    }
    fn advance_plane(
        &mut self,
        map: &Map,
        plane: &mut Plane<Writer<u16>>,
        c: usize,
        (smooth, last): (usize, bool),
    ) -> usize {
        let s = map.s;
        let dy = if c == 0 { 1 } else { s.sub().1 };
        let size = (1 << s.ctb) / dy;
        let (stride, h) = (plane.stride, plane.h);
        let mut end = if last { h } else { self.ready * size };
        if self.deblock {
            self.deblock_plane(map, plane, (c, size), smooth);
            if !last {
                end = (smooth * size).saturating_sub(4)
            }
        }
        let from = self.done[c];
        if !last && (self.offset || !self.deblock) {
            // Offsets depend on the next line.
            end = end.saturating_sub(1)
        }
        if self.offset && end > from {
            self.offset_plane(map, plane, (c, size), (from, end));
        }
        self.done[c] = end.max(from);
        plane.data.open(self.done[c] * stride);
        self.done[c] * dy
    }
    fn deblock_plane(
        &self,
        map: &Map,
        plane: &mut Plane<Writer<u16>>,
        (c, size): (usize, usize),
        smooth: usize,
    ) {
        let (stride, h) = (plane.stride, plane.h);
        for row in self.smooth..smooth {
            let (a, b) = (row * size, ((row + 1) * size).min(h));
            let part = &mut plane.data.from(a * stride)[..(b - a) * stride];
            map.edges(c, false, part, (stride, a));
            // Horizontal edges change three rows above them.
            let a = a.saturating_sub(4);
            let b = if b == h { h } else { b - 4 };
            let part = &mut plane.data.from(a * stride)[..(b - a) * stride];
            map.edges(c, true, part, (stride, a));
        }
    }
    fn offset_plane(
        &mut self,
        map: &Map,
        plane: &mut Plane<Writer<u16>>,
        (c, size): (usize, usize),
        (from, end): (usize, usize),
    ) {
        let (stride, h) = (plane.stride, plane.h);
        let copy = &mut self.lines[c];
        let top = from.saturating_sub(1);
        // The line before is there from the last time.
        copy.truncate((from - top) * stride);
        let more = (end + 1).min(h) - from;
        copy.extend_from_slice(&plane.data.from(from * stride)[..more * stride]);
        let out = plane.data.from(from * stride);
        for row in from / size..end.div_ceil(size) {
            map.offset(
                c,
                row,
                from..end,
                Samples::new((copy, top), (out, from), stride),
            )
        }
        copy.copy_within((end - 1 - top) * stride..(end - top) * stride, 0);
    }
}
wide! {
    /// Offset samples that are below or above their neighbours `p` and `q`.
    fn edge_offset(to: &mut [u16], mid: &[u16], p: &[u16], q: &[u16], offset: &[i16; 4], max: i32) {
        let [deep, low, high, top] = *offset;
        let n = to.len();
        let (mid, p, q) = (&mid[..n], &p[..n], &q[..n]);
        for i in 0..n {
            let v = mid[i];
            let sum = (v > p[i]) as i16 + (v > q[i]) as i16 - (v < p[i]) as i16 - (v < q[i]) as i16;
            let pick = |n: i16, v: i16| if sum == n { v } else { 0 };
            let add = pick(-2, deep) | pick(-1, low) | pick(1, high) | pick(2, top);
            to[i] = (v as i32 + add as i32).clamp(0, max) as u16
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

mod neighbours;
use neighbours::Neighbours;

#[test]
fn trail_publishes_contiguous_rows_even_when_tiles_arrive_out_of_order() {
    let mut trail = Trail {
        left: vec![2, 2, 2],
        ..Default::default()
    };
    assert!(!trail.step(1));
    assert!(!trail.step(1));
    assert!(!trail.step(0));
    assert_eq!(trail.ready, 0);
    assert!(trail.step(0));
    assert_eq!(trail.ready, 2);
    assert!(!trail.complete());
    assert!(!trail.step(2));
    assert!(trail.step(2));
    assert!(trail.complete());
}
