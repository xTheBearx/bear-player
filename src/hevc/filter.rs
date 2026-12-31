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
        let slice = self.slice(x, y);
        if slice.disabled {
            return 0;
        }
        let l = self.s.ctb;
        if (if down { y } else { x }) & ((1 << l) - 1) == 0 {
            let at = |x: usize, y: usize| (y >> l) * pic.ctbs + (x >> l);
            if !slice.across && self.slice(px, py).first != slice.first {
                return 0;
            }
            if pic.tile[at(x, y)] != pic.tile[at(px, py)]
                && !self.p.tiles.as_ref().is_some_and(|t| t.across)
            {
                return 0;
            }
        }
        if (info | pic.info[p]) & Canvas::INTRA != 0 {
            return 2;
        }
        if info & unit != 0 && (info | pic.info[p]) & Canvas::CODED != 0 {
            return 1;
        }
        let (a, b) = (pic.motion.all()[p], pic.motion.all()[q]);
        let other = self.slice(px, py);
        if a == b && std::ptr::eq(slice, other) {
            return 0;
        }
        usize::from(different(a, other, b, slice))
    }
}
fn different(a: Motion, sa: &SliceInfo, b: Motion, sb: &SliceInfo) -> bool {
    let poc = |m: Motion, s: &SliceInfo, i: usize| {
        (m.refs[i] >= 0).then(|| s.refs[i][m.refs[i] as usize & 15].0)
    };
    let (p, q) = (
        [poc(a, sa, 0), poc(a, sa, 1)],
        [poc(b, sb, 0), poc(b, sb, 1)],
    );
    let far = |a: Vector, b: Vector| {
        (a.x as i32 - b.x as i32).abs() >= 4 || (a.y as i32 - b.y as i32).abs() >= 4
    };
    let count = |v: &[Option<i32>; 2]| v.iter().flatten().count();
    if count(&p) != count(&q) {
        return true;
    }
    if count(&p) == 1 {
        let (i, j) = (p[0].is_none() as usize, q[0].is_none() as usize);
        return p[i] != q[j] || far(a.v[i], b.v[j]);
    }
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

/// Four lines across a luma edge. `a` steps over the edge, `b` along it.
fn luma(d: &mut [u16], edge: Edge, beta: i32) {
    let Edge {
        at,
        across: a,
        along: b,
        tc,
        max,
        exact,
    } = edge;
    let v = |d: &[u16], line: usize, i: isize| {
        d[(at + line * b).wrapping_add_signed(i * a as isize)] as i32
    };
    let second = |i: isize, line: usize| {
        let s = if i < 0 { -1 } else { 1 };
        (v(d, line, i + 2 * s) - 2 * v(d, line, i + s) + v(d, line, i)).abs()
    };
    let (p0, p3, q0, q3) = (second(-1, 0), second(-1, 3), second(0, 0), second(0, 3));
    if p0 + p3 + q0 + q3 >= beta {
        return;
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
    for line in 0..4 {
        let start = at + line * b;
        let [p3, p2, p1, p0, q0, q1, q2, q3]: [i32; 8] =
            std::array::from_fn(|i| d[start + i * a - 4 * a] as i32);
        let mut set = |i: isize, v: i32| {
            if !exact[usize::from(i >= 0)] {
                d[start.wrapping_add_signed(i * a as isize)] = v as u16
            }
        };
        if strong {
            let near = |v: i32, old: i32| v.clamp(old - 2 * tc, old + 2 * tc);
            set(-1, near((p2 + 2 * p1 + 2 * p0 + 2 * q0 + q1 + 4) >> 3, p0));
            set(-2, near((p2 + p1 + p0 + q0 + 2) >> 2, p1));
            set(-3, near((2 * p3 + 3 * p2 + p1 + p0 + q0 + 4) >> 3, p2));
            set(0, near((p1 + 2 * p0 + 2 * q0 + 2 * q1 + q2 + 4) >> 3, q0));
            set(1, near((p0 + q0 + q1 + q2 + 2) >> 2, q1));
            set(2, near((p0 + q0 + q1 + 3 * q2 + 2 * q3 + 4) >> 3, q2));
            continue;
        }
        let delta = (9 * (q0 - p0) - 3 * (q1 - p1) + 8) >> 4;
        if delta.abs() >= 10 * tc {
            continue;
        }
        let delta = delta.clamp(-tc, tc);
        set(-1, (p0 + delta).clamp(0, max));
        set(0, (q0 - delta).clamp(0, max));
        let half = tc >> 1;
        if more_p {
            let e = ((((p2 + p0 + 1) >> 1) - p1 + delta) >> 1).clamp(-half, half);
            set(-2, (p1 + e).clamp(0, max))
        }
        if more_q {
            let e = ((((q2 + q0 + 1) >> 1) - q1 - delta) >> 1).clamp(-half, half);
            set(1, (q1 + e).clamp(0, max))
        }
    }
}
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
impl Map<'_> {
    /// Filter the edges of one direction that lie in some rows of a plane.
    /// `data` starts at row `first`, which counts samples of the plane.
    fn edges(
        &self,
        c: usize,
        down: bool,
        data: &mut [u16],
        stride: usize,
        first: usize,
        rows: usize,
    ) {
        let s = self.s;
        let (dx, dy) = if c == 0 { (1, 1) } else { s.sub() };
        let depth = s.depth[c.min(1)];
        let max = (1i32 << depth) - 1;
        // Chroma edges lie on a grid of eight chroma samples.
        let grid = 8 * if down { dy } else { dx };
        let (step_x, step_y) = if down { (4, grid) } else { (grid, 4) };
        let top = first * dy;
        let bottom = (first + rows) * dy;
        let start = if down {
            top.next_multiple_of(grid).max(grid)
        } else {
            top
        };
        for y in (start..bottom.min(s.h)).step_by(step_y) {
            for x in (if down { 0 } else { grid }..s.w).step_by(step_x) {
                let bs = self.strength(x, y, down);
                if bs == 0 || c > 0 && bs < 2 {
                    continue;
                }
                let q = self.pic.cell(x, y);
                let p = if down { q - self.pic.cols } else { q - 1 };
                let slice = self.slice(x, y);
                let qp = (self.pic.qp[q] as i32 + self.pic.qp[p] as i32 + 1) >> 1;
                let exact = [p, q].map(|i| self.pic.info[i] & Canvas::EXACT != 0);
                let at = (y / dy - first) * stride + x / dx;
                let (a, b) = if down { (stride, 1) } else { (1, stride) };
                let scale = 1 << (depth - 8);
                let edge = |i: i32| Edge {
                    at,
                    across: a,
                    along: b,
                    tc: TC[i as usize] as i32 * scale,
                    max,
                    exact,
                };
                if c == 0 {
                    let beta = BETA[(qp + slice.beta).clamp(0, 51) as usize] as i32 * scale;
                    let i = (qp + 2 * (bs as i32 - 1) + slice.tc).clamp(0, 53);
                    luma(data, edge(i), beta)
                } else {
                    let qp = qp + self.p.chroma[c - 1];
                    let qp = unit::chroma_qp(qp, s.format);
                    let i = (qp + 2 + slice.tc).clamp(0, 53);
                    let lines = 4 / if down { dx } else { dy };
                    chroma(data, edge(i), lines)
                }
            }
        }
    }
    /// Apply sample adaptive offset to some lines of a row of tree blocks.
    /// `source` and `out` begin at the given lines of the plane.
    fn offset(
        &self,
        c: usize,
        row: usize,
        lines: Range<usize>,
        (source, top): (&[u16], usize),
        (out, first): (&mut [u16], usize),
        stride: usize,
    ) {
        let s = self.s;
        let pic = self.pic;
        let (dx, dy) = if c == 0 { (1, 1) } else { s.sub() };
        let (w, h) = (s.w / dx, s.h / dy);
        let (sw, sh) = ((1 << s.ctb) / dx, (1 << s.ctb) / dy);
        let depth = s.depth[c.min(1)];
        let max = ((1u32 << depth) - 1) as i32;
        let y0 = row * sh;
        let height = sh.min(h - y0);
        let lines = lines.start.max(y0) - y0..lines.end.min(y0 + height) - y0;
        for col in 0..pic.ctbs {
            let k = row * pic.ctbs + col;
            let sao = pic.sao[k][c];
            if sao.kind == 0 {
                continue;
            }
            let x0 = col * sw;
            let width = sw.min(w - x0);
            if sao.kind == 1 {
                let mut table = [0i32; 32];
                for i in 0..4 {
                    table[(sao.start as usize + i) % 32] = sao.offset[i] as i32
                }
                let shift = depth - 5;
                for y in lines.clone() {
                    let at = (y0 + y - first) * stride + x0;
                    let from = &source[(y0 + y - top) * stride + x0..][..width];
                    for (o, &v) in out[at..at + width].iter_mut().zip(from) {
                        *o = (v as i32 + table[(v >> shift) as usize & 31]).clamp(0, max) as u16
                    }
                }
            } else {
                let (ax, ay) = [(1, 0), (0, 1), (1, 1), (-1, 1)][sao.start as usize];
                let (ax, ay): (isize, isize) = (ax, ay);
                // Whether the filter may look into each neighbouring block.
                let open: [[bool; 3]; 3] = std::array::from_fn(|j| {
                    std::array::from_fn(|i| self.open(k, col + i, row + j))
                });
                let mut line = |y: usize, a: usize, b: usize| {
                    let from = (y0 + y - top) * stride + x0;
                    let side = ay * stride as isize + ax;
                    let mid = &source[from + a..from + b];
                    let p = &source[(from + a).wrapping_add_signed(-side)..][..b - a];
                    let q = &source[(from + a).wrapping_add_signed(side)..][..b - a];
                    let to = &mut out[(y0 + y - first) * stride + x0 + a..][..b - a];
                    edge_offset(to, mid, p, q, &sao.offset, max)
                };
                edge_ranges(lines.clone(), (width, height), (ax, ay), open, &mut line);
            }
            if self.p.loss || s.pcm.is_some_and(|p| p.unfiltered) {
                let lines = y0 + lines.start..y0 + lines.end;
                self.restore(
                    (source, top),
                    (out, first),
                    stride,
                    (dx, dy),
                    x0..x0 + width,
                    lines,
                )
            }
        }
    }
    /// Put back samples of lossless blocks, which no filter may change.
    fn restore(
        &self,
        (source, top): (&[u16], usize),
        (out, first): (&mut [u16], usize),
        stride: usize,
        (dx, dy): (usize, usize),
        columns: Range<usize>,
        lines: Range<usize>,
    ) {
        let w = 4 / dx;
        for y in lines {
            for x in columns.clone().step_by(w) {
                let cell = self.pic.cell(x * dx, y * dy);
                if self.pic.info[cell] & Canvas::EXACT != 0 {
                    out[(y - first) * stride + x..][..w]
                        .copy_from_slice(&source[(y - top) * stride + x..][..w])
                }
            }
        }
    }
    /// May block `k` use samples of the block one left of and above (col, row)?
    fn open(&self, k: usize, col: usize, row: usize) -> bool {
        let pic = self.pic;
        if col == 0 || row == 0 || col > pic.ctbs || row > pic.slice.all().len() / pic.ctbs {
            return false;
        }
        let other = (row - 1) * pic.ctbs + col - 1;
        if other == k {
            return true;
        }
        if pic.tile[k] != pic.tile[other] && !self.p.tiles.as_ref().is_some_and(|t| t.across) {
            return false;
        }
        let slice = |k: usize| pic.slices.get(pic.slice.all()[k] as usize);
        let (Some(a), Some(b)) = (slice(k), slice(other)) else {
            return false;
        };
        if a.first == b.first {
            return true;
        }
        // The slice decoded later decides.
        if pic.slice.all()[k] > pic.slice.all()[other] {
            a.across
        } else {
            b.across
        }
    }
}
/// Run `work` over parts of a plane, each with its first row.
fn split(
    data: &mut [u16],
    stride: usize,
    size: usize,
    shift: usize,
    threads: usize,
    work: impl Fn(usize, &mut [u16]) + Sync,
) {
    // The first part is longer by `shift` rows less than the others so that
    // boundaries fall between edges.
    let head = (size - shift) * stride;
    let head = head.min(data.len());
    let (first, rest) = data.split_at_mut(head);
    let mut parts = vec![(0, first)];
    for (i, part) in rest.chunks_mut(size * stride).enumerate() {
        parts.push(((i + 1) * size - shift, part))
    }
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
        let size = (1 << s.ctb) / dy;
        let stride = plane.stride;
        if deblock {
            split(plane.data.from(0), stride, size, 0, threads, |row, part| {
                map.edges(c, false, part, stride, row, part.len() / stride)
            });
            // Horizontal edges change three rows above and below them.
            split(plane.data.from(0), stride, size, 4, threads, |row, part| {
                map.edges(c, true, part, stride, row, part.len() / stride)
            })
        }
        if map.pic.sao.iter().any(|v| v[c].kind != 0) {
            let mut copy = spare.pop().unwrap_or_default();
            copy.clear();
            copy.extend_from_slice(plane.data.all());
            split(plane.data.from(0), stride, size, 0, threads, |row, part| {
                let lines = row..row + size;
                map.offset(c, row / size, lines, (&copy, 0), (part, row), stride)
            });
            spare.push(copy)
        }
    }
    pic.planes = planes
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
            let dy = if c == 0 { 1 } else { s.sub().1 };
            let size = (1 << s.ctb) / dy;
            let (stride, h) = (plane.stride, plane.h);
            let mut end = if last { h } else { ready * size };
            if self.deblock {
                for row in self.smooth..smooth {
                    let (a, b) = (row * size, ((row + 1) * size).min(h));
                    let part = &mut plane.data.from(a * stride)[..(b - a) * stride];
                    map.edges(c, false, part, stride, a, b - a);
                    // Horizontal edges change three rows above them.
                    let a = a.saturating_sub(4);
                    let b = if b == h { h } else { b - 4 };
                    let part = &mut plane.data.from(a * stride)[..(b - a) * stride];
                    map.edges(c, true, part, stride, a, b - a);
                }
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
                let copy = &mut self.lines[c];
                let top = from.saturating_sub(1);
                // The line before is there from the last time.
                copy.truncate((from - top) * stride);
                let more = (end + 1).min(h) - from;
                copy.extend_from_slice(&plane.data.from(from * stride)[..more * stride]);
                let out = plane.data.from(from * stride);
                for row in from / size..end.div_ceil(size) {
                    map.offset(c, row, from..end, (copy, top), (out, from), stride)
                }
                copy.copy_within((end - 1 - top) * stride..(end - top) * stride, 0);
            }
            self.done[c] = end.max(from);
            plane.data.open(self.done[c] * stride);
            lines = lines.min(self.done[c] * dy)
        }
        self.smooth = smooth;
        pic.planes = planes;
        pic.image.lines.set(lines)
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

// Skip taps outside the picture, slice or tile. A diagonal can reach
// a single corner even when the center of the row is unavailable.
fn edge_ranges(
    lines: Range<usize>,
    (width, height): (usize, usize),
    (ax, ay): (isize, isize),
    open: [[bool; 3]; 3],
    mut line: impl FnMut(usize, usize, usize),
) {
    for y in lines {
        let zone = |i: isize, n: usize| {
            if i < 0 {
                0
            } else if i as usize >= n {
                2
            } else {
                1
            }
        };
        let edge = y == 0 || y + 1 == height;
        let fits = |x: usize| {
            [(-ax, -ay), (ax, ay)]
                .iter()
                .all(|&(i, j)| open[zone(y as isize + j, height)][zone(x as isize + i, width)])
        };
        let (mut a, mut b) = (0, width);
        if ax != 0 {
            if !fits(0) {
                a = 1
            }
            if width > 1 && !fits(width - 1) {
                b = width - 1
            }
        }
        if (!edge || ay == 0 || fits(width / 2)) && a < b {
            line(y, a, b)
        } else if edge && ax != 0 {
            // Only a corner block may be reachable here.
            if a == 0 {
                line(y, 0, 1)
            }
            if b == width && width > 1 {
                line(y, width - 1, width)
            }
        }
    }
}
#[test]
fn horizontal_edges_exclude_closed_neighbors() {
    let mut rows = Vec::new();
    let mut open = [[false; 3]; 3];
    open[1][1] = true;
    edge_ranges(0..2, (4, 2), (1, 0), open, |y, a, b| rows.push((y, a, b)));
    assert_eq!(rows, [(0, 1, 3), (1, 1, 3)]);
}
