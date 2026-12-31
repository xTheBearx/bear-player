// Deblocking of block edges, H.266 8.8.3.
use super::{filter::Frame, picture::*};
const TC: [u16; 66] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 4, 4, 4, 4, 5, 5, 5, 5, 7, 7, 8, 9,
    10, 10, 11, 13, 14, 15, 17, 19, 21, 24, 25, 29, 33, 36, 41, 45, 51, 57, 64, 71, 80, 89, 100,
    112, 125, 141, 157, 177, 198, 222, 250, 280, 314, 352, 395,
];
fn beta(q: i32, depth: usize) -> i32 {
    let q = q.clamp(0, 63);
    let v = match q {
        0..16 => 0,
        16..29 => q - 10,
        _ => 2 * q - 38,
    };
    v << (depth - 8)
}
fn tc(q: i32, depth: usize) -> i32 {
    let v = TC[q.clamp(0, 65) as usize] as i32;
    if depth < 10 {
        (v + (1 << (9 - depth))) >> (10 - depth)
    } else {
        v << (depth - 10)
    }
}
/// Four lines across an edge. `a` steps away from it and `s` along it.
struct Edge<'a> {
    d: &'a mut [u16],
    at: usize,
    a: usize,
    s: usize,
    tc: i32,
    top: i32,
    /// Sides that stay as they are.
    keep: [bool; 2],
}
mod edge;

/// Whether the motion on two sides of an edge differs visibly.
fn moved(c: &Canvas, (a, b): (usize, usize), slices: [u16; 2], copy: bool) -> bool {
    let (m, n) = (&c.motion[a], &c.motion[b]);
    let far =
        |i: usize, j: usize| (m.v[i].x - n.v[j].x).abs() >= 8 || (m.v[i].y - n.v[j].y).abs() >= 8;
    if copy {
        return far(0, 0);
    }
    // Pictures count, not their place in a list.
    let name = |refs: &[i8; 2], slice: u16| -> [Option<i32>; 2] {
        std::array::from_fn(|l| {
            let i = usize::try_from(refs[l]).ok()?;
            Some(c.slices[slice as usize].refs[l].get(i)?.0)
        })
    };
    let (p, q) = (name(&m.refs, slices[0]), name(&n.refs, slices[1]));

    if p == q {
        return same_order(p, far);
    }
    if p[0] == q[1] && p[1] == q[0] {
        return p[0].is_some() && far(0, 1) || p[1].is_some() && far(1, 0);
    }
    true
}
fn same_order(p: [Option<i32>; 2], far: impl Fn(usize, usize) -> bool) -> bool {
    if p[0] != p[1] {
        return p[0].is_some() && far(0, 0) || p[1].is_some() && far(1, 1);
    }
    (far(0, 0) || far(1, 1)) && (far(0, 1) || far(1, 0))
}
/// Two neighbouring luma units, their transform flags and shared boundary.
struct Boundary<'a> {
    units: (&'a Unit, &'a Unit),
    cells: (usize, usize),
    blocks: (u16, u16),
    edge: bool,
    part: bool,
}
impl Boundary<'_> {
    fn strength(&self, pic: &Canvas, same: bool, slices: [u16; 2]) -> i32 {
        let (p, q) = self.units;
        if p.is(Unit::DELTA) && q.is(Unit::DELTA) {
            0
        } else if full(p, q) {
            2
        } else {
            self.weak(pic, same, slices) as i32
        }
    }
    fn weak(&self, pic: &Canvas, same: bool, slices: [u16; 2]) -> bool {
        let (p, q) = self.units;
        let (a, b) = self.blocks;
        let (edge, part) = (self.edge, self.part);
        edge && (a | b) & HAS != 0
            || (!same || part)
                && (p.mode != q.mode
                    || p.mode != PALETTE && moved(pic, self.cells, slices, p.mode == COPY))
    }
    fn lengths(&self, side: &Side, down: bool, inner: usize) -> [usize; 2] {
        let (p, q) = self.units;
        let (a, b) = self.blocks;
        let (edge, part) = (self.edge, self.part);
        let mut n = lengths(a, b, edge, down);
        if inner == 0 {
            if q.is(Unit::SUBBLOCKS) {
                n[1] = n[1].min(5)
            }
            if p.is(Unit::SUBBLOCKS) {
                n[0] = n[0].min(5)
            }
        } else if part {
            n = self.subblock_lengths(side, (down, inner), n);
        }
        n
    }
    fn subblock_lengths(
        &self,
        side: &Side,
        (down, inner): (bool, usize),
        mut n: [usize; 2],
    ) -> [usize; 2] {
        let q = self.units.1;
        let edge = self.edge;
        let cell = self.cells.1;
        let step = if down { side.cols } else { 1 };
        let is = |c: usize| side.edges[c] >> down as usize & LEFT != 0;
        let size = 1 << if down { q.h } else { q.w };
        if edge {
            n = n.map(|n| n.min(5))
        } else if is(cell - step) || is(cell + step) {
            n = [1; 2]
        } else if inner == 8 || inner + 8 == size || is(cell - 2 * step) || is(cell + 2 * step) {
            n = [2; 2]
        }
        n
    }
}

fn lengths(a: u16, b: u16, edge: bool, down: bool) -> [usize; 2] {
    let shift = 4 * down as usize;
    let (pw, qw) = (a >> shift & 15, b >> shift & 15);
    let length = |w: u16| match () {
        _ if pw <= 2 || qw <= 2 => 1,
        _ if w >= 5 => 7,
        _ => 3,
    };
    if edge {
        [length(pw), length(qw)]
    } else {
        [3; 2]
    }
}
fn full(p: &Unit, q: &Unit) -> bool {
    p.mode == INTRA || q.mode == INTRA || p.is(Unit::COMBINED) || q.is(Unit::COMBINED)
}
struct Luma<'a> {
    units: (&'a Unit, &'a Unit),
    strength: i32,
    lengths: [usize; 2],
    border: bool,
}
struct Chroma<'a> {
    units: (&'a Unit, &'a Unit),
    blocks: (u16, u16),
    full: bool,
    long: bool,
    border: bool,
}
impl Frame<'_> {
    /// Filter the edges of one direction in a row of tree blocks.
    pub fn deblock(&mut self, row: usize, down: bool) {
        let size = 1 << (self.s.ctb - 2);
        let cols = self.side.cols;
        let rows = self.side.cells / cols;
        for y in row * size..((row + 1) * size).min(rows) {
            if down && y == 0 {
                continue;
            }
            for start in (0..cols).step_by(size) {
                let block = row * self.pic.ctbs + start / size;
                let slice = self.pic.slice[block];
                self.deblock_block((start, size), (block, slice), y, down);
            }
        }
    }
    fn deblock_block(
        &mut self,
        (start, size): (usize, usize),
        (block, slice): (usize, u16),
        y: usize,
        down: bool,
    ) {
        if slice == Canvas::NONE || self.pic.slices[slice as usize].deblock.off {
            return;
        }
        let end = (start + size).min(self.side.cols);
        // Limits of tiles, slices and subpictures.
        let first = if down {
            y.is_multiple_of(size) && !self.joined(block, block - self.pic.ctbs, true)
        } else {
            start > 0 && !self.joined(block, block - 1, true)
        };
        if down && (first || self.bounds[1].contains(&(4 * y))) {
            return;
        }
        self.deblock_cells(start..end, y, (first, down), slice);
    }
    fn deblock_cells(
        &mut self,
        cells: std::ops::Range<usize>,
        y: usize,
        (first, down): (bool, bool),
        slice: u16,
    ) {
        let start = cells.start;
        for x in cells {
            if !down && (x == 0 || x == start && first || self.bounds[0].contains(&(4 * x))) {
                continue;
            }
            self.cell(x, y, down, slice)
        }
    }
    #[inline]
    fn cell(&mut self, x: usize, y: usize, down: bool, slice: u16) {
        let cell = y * self.side.cols + x;
        let bits = self.side.edges[cell] >> down as usize;
        if bits & (LEFT | PART | LEFT_CHROMA) == 0 {
            return;
        }
        let other = if down {
            cell - self.side.cols
        } else {
            cell - 1
        };
        let at = if down { y } else { x };
        if bits & (LEFT | PART) != 0 && self.side.owner[0][cell] != Side::NONE {
            self.luma((cell, other), [x, y], down, slice)
        }
        let far = (8 << if down { self.dy } else { self.dx }) / 4;
        if bits & LEFT_CHROMA != 0 && at.is_multiple_of(far) && self.pic.planes.len() > 1 {
            self.chroma((cell, other), [x, y], down, slice)
        }
    }
    fn luma(&mut self, (cell, other): (usize, usize), [x, y]: [usize; 2], down: bool, slice: u16) {
        let Some((boundary, same, inner)) = luma_boundary(self.side, (cell, other), [x, y], down)
        else {
            return;
        };
        let row = 1 << (self.s.ctb - 2);
        let before = if down {
            slice_at(self.pic, x / row, (y - 1) / row)
        } else {
            slice_at(self.pic, (x - 1) / row, y / row)
        };
        let strength = boundary.strength(self.pic, same, [before, slice]);
        if strength == 0 {
            return;
        }
        let n = boundary.lengths(self.side, down, inner);

        let options = Luma {
            units: boundary.units,
            strength,
            lengths: n,
            border: down && y.is_multiple_of(row),
        };
        self.filter_luma([x, y], down, slice, options);
    }
    fn filter_luma(&mut self, [x, y]: [usize; 2], down: bool, slice: u16, options: Luma) {
        let (p, q) = options.units;
        let n = options.lengths;
        let plane = &mut self.pic.planes[0];
        let (s, a) = steps(down, plane.stride);
        let at = 4 * (y * plane.stride + x);
        let mut quantiser = (p.qp as i32 + q.qp as i32 + 1) >> 1;

        quantiser += luma_offset(&self.s.ladf, &plane.data, at, (a, s));
        let d = &self.pic.slices[slice as usize].deblock;
        let depth = self.s.depth;
        let limit = tc(quantiser + 2 * (options.strength - 1) + d.tc[0], depth);
        let beta = beta(quantiser + d.beta[0], depth);
        if limit == 0 || beta == 0 {
            return;
        }
        Edge {
            d: &mut plane.data,
            at,
            a,
            s,
            tc: limit,
            top: (1 << depth) - 1,
            keep: [p.mode == PALETTE, q.mode == PALETTE],
        }
        .luma(beta, n[0], n[1], options.border)
    }
    fn chroma(
        &mut self,
        (cell, other): (usize, usize),
        [x, y]: [usize; 2],
        down: bool,
        slice: u16,
    ) {
        let border = down && (4 * y).is_multiple_of(1 << self.s.ctb);
        let Some(options) = chroma_boundary(self.side, (cell, other), down, border) else {
            return;
        };
        for c in 1..3 {
            if let Some(limits) = self.chroma_limits(c, slice, &options) {
                self.filter_chroma(c, ([x, y], down), limits, &options);
            }
        }
    }
    fn chroma_limits(&self, c: usize, slice: u16, options: &Chroma) -> Option<(i32, i32)> {
        let Chroma {
            units: (p, q),
            blocks: (a, b),
            full,
            long,
            ..
        } = *options;
        let depth = self.s.depth;
        let coded = (a | b) & [HAS, HAS_CR][c - 1] != 0;
        let strength = if full { 2 } else { coded as i32 };
        if strength == 0 || strength == 1 && !long {
            return None;
        }
        let quantiser =
            |u: &Unit, v: u16| u.chroma[if v & HAS_JOINT != 0 { 2 } else { c - 1 }] as i32;
        let level = (quantiser(p, a) + quantiser(q, b) + 1) >> 1;
        let d = &self.pic.slices[slice as usize].deblock;
        let limit = tc(level + 2 * (strength - 1) + d.tc[c], depth);
        let beta = beta(level + d.beta[c], depth);

        (limit != 0).then_some((limit, beta))
    }
    fn filter_chroma(
        &mut self,
        c: usize,
        ([x, y], down): ([usize; 2], bool),
        (limit, beta): (i32, i32),
        options: &Chroma,
    ) {
        let (p, q) = options.units;
        let depth = self.s.depth;
        let plane = &mut self.pic.planes[c];
        let (s, a) = steps(down, plane.stride);
        let at = ((4 * y) >> self.dy) * plane.stride + ((4 * x) >> self.dx);
        Edge {
            d: &mut plane.data,
            at,
            a,
            s,
            tc: limit,
            top: (1 << depth) - 1,
            keep: [p.mode == PALETTE, q.mode == PALETTE],
        }
        .chroma(
            beta,
            options.long,
            options.border,
            4 >> if down { self.dx } else { self.dy },
        )
    }
}
fn steps(down: bool, stride: usize) -> (usize, usize) {
    if down { (1, stride) } else { (stride, 1) }
}
fn chroma_boundary(
    side: &Side,
    (cell, other): (usize, usize),
    down: bool,
    border: bool,
) -> Option<Chroma<'_>> {
    let (q, p) = (side.owner[1][cell], side.owner[1][other]);
    if p == Side::NONE || q == Side::NONE {
        return None;
    }
    let (p, q) = (&side.units[p as usize], &side.units[q as usize]);
    if p.is(Unit::DELTA_CHROMA) && q.is(Unit::DELTA_CHROMA) {
        return None;
    }
    let (a, b) = (side.blocks[1][other], side.blocks[1][cell]);
    let full = full(p, q);
    let shift = 4 * down as usize;
    let long = a >> shift & 15 >= 3 && b >> shift & 15 >= 3;
    Some(Chroma {
        units: (p, q),
        blocks: (a, b),
        full,
        long,
        border,
    })
}
fn slice_at(c: &Canvas, x: usize, y: usize) -> u16 {
    c.slice[y * c.ctbs + x]
}

fn luma_boundary(
    side: &Side,
    (cell, other): (usize, usize),
    [x, y]: [usize; 2],
    down: bool,
) -> Option<(Boundary<'_>, bool, usize)> {
    let (q, p) = (side.owner[0][cell], side.owner[0][other]);
    if p == Side::NONE {
        return None;
    }
    let same = p == q;
    let (p, q) = (&side.units[p as usize], &side.units[q as usize]);
    let edge = side.edges[cell] >> down as usize & LEFT != 0;
    let inner = if down {
        4 * y - q.y as usize
    } else {
        4 * x - q.x as usize
    };
    let (a, b) = (side.blocks[0][other], side.blocks[0][cell]);
    let part = q.is(Unit::SUBBLOCKS) && inner.is_multiple_of(8);
    let boundary = Boundary {
        units: (p, q),
        cells: (other, cell),
        blocks: (a, b),
        edge,
        part,
    };

    Some((boundary, same, inner))
}
fn luma_offset(ladf: &[(i32, i32)], d: &[u16], at: usize, (a, s): (usize, usize)) -> i32 {
    if ladf.is_empty() {
        return 0;
    }
    let level =
        (d[at] as i32 + d[at - a] as i32 + d[at + 3 * s] as i32 + d[at + 3 * s - a] as i32) >> 2;
    let mut offset = ladf[0].1;
    for &(bound, v) in &ladf[1..] {
        if level <= bound {
            break;
        }
        offset = v
    }
    offset
}

#[test]
fn short_transform_limits_both_sides_of_the_edge() {
    assert_eq!(lengths(0x52, 0x55, true, false), [1, 1]);
    assert_eq!(lengths(0x52, 0x55, true, true), [7, 7]);
    assert_eq!(lengths(0x52, 0x55, false, false), [3, 3]);
}
