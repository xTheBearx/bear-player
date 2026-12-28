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
impl Edge<'_> {
    #[inline(always)]
    fn p(&self, i: usize, k: usize) -> i32 {
        self.d[self.at + k * self.s - (i + 1) * self.a] as i32
    }
    #[inline(always)]
    fn q(&self, i: usize, k: usize) -> i32 {
        self.d[self.at + k * self.s + i * self.a] as i32
    }
    #[inline(always)]
    fn set_p(&mut self, i: usize, k: usize, v: i32) {
        if !self.keep[0] {
            self.d[self.at + k * self.s - (i + 1) * self.a] = v as u16
        }
    }
    #[inline(always)]
    fn set_q(&mut self, i: usize, k: usize, v: i32) {
        if !self.keep[1] {
            self.d[self.at + k * self.s + i * self.a] = v as u16
        }
    }
    /// Filter luma with lengths up to `np` and `nq`.
    fn luma(&mut self, beta: i32, mut np: usize, nq: usize, border: bool) {
        let tc = self.tc;
        let bend = |a: i32, b: i32, c: i32| (a - 2 * b + c).abs();
        let mut dp = [0; 2];
        let mut dq = [0; 2];
        for (i, k) in [0, 3].into_iter().enumerate() {
            dp[i] = bend(self.p(2, k), self.p(1, k), self.p(0, k));
            dq[i] = bend(self.q(2, k), self.q(1, k), self.q(0, k))
        }
        let large = [np > 3 && !border, nq > 3];
        let strong = np >= 3 && nq >= 3;
        let slope = |e: &Self, k: usize| {
            [
                (e.p(3, k) - e.p(0, k)).abs(),
                (e.q(3, k) - e.q(0, k)).abs(),
                (e.p(0, k) - e.q(0, k)).abs(),
            ]
        };
        if large[0] || large[1] {
            if !large[0] {
                np = 3
            }
            let mut ds = [0; 2];
            for (i, k) in [0, 3].into_iter().enumerate() {
                let mut l = [dp[i], dq[i]];
                if large[0] {
                    l[0] = (l[0] + bend(self.p(5, k), self.p(4, k), self.p(3, k)) + 1) >> 1
                }
                if large[1] {
                    l[1] = (l[1] + bend(self.q(5, k), self.q(4, k), self.q(3, k)) + 1) >> 1
                }
                ds[i] = l[0] + l[1]
            }
            if ds[0] + ds[1] < beta
                && [0, 3].into_iter().enumerate().all(|(i, k)| {
                    let [mut sp, mut sq, across] = slope(self, k);
                    if np == 7 {
                        sp += (self.p(7, k) - self.p(6, k) - self.p(5, k) + self.p(4, k)).abs()
                    }
                    if nq == 7 {
                        sq += (self.q(4, k) - self.q(5, k) - self.q(6, k) + self.q(7, k)).abs()
                    }
                    if large[0] {
                        sp = (sp + (self.p(3, k) - self.p(np, k)).abs() + 1) >> 1
                    }
                    if large[1] {
                        sq = (sq + (self.q(3, k) - self.q(nq, k)).abs() + 1) >> 1
                    }
                    2 * ds[i] < beta >> 4 && sp + sq < (3 * beta) >> 5 && across < (5 * tc + 1) >> 1
                })
            {
                return self.long(np, nq);
            }
        }
        if dp[0] + dp[1] + dq[0] + dq[1] >= beta {
            return;
        }
        if strong
            && [0, 3].into_iter().enumerate().all(|(i, k)| {
                let [sp, sq, across] = slope(self, k);
                2 * (dp[i] + dq[i]) < beta >> 2 && sp + sq < beta >> 3 && across < (5 * tc + 1) >> 1
            })
        {
            return self.strong();
        }
        let side = (beta + (beta >> 1)) >> 3;
        let both = np > 1 && nq > 1;
        self.weak([both && dp[0] + dp[1] < side, both && dq[0] + dq[1] < side])
    }
    fn strong(&mut self) {
        let tc = self.tc;
        let near = |v: i32, old: i32, n: i32| v.clamp(old - n * tc, old + n * tc);
        for k in 0..4 {
            let [p0, p1, p2, p3] = std::array::from_fn(|i| self.p(i, k));
            let [q0, q1, q2, q3] = std::array::from_fn(|i| self.q(i, k));
            self.set_p(0, k, near((p2 + 2 * (p1 + p0 + q0) + q1 + 4) >> 3, p0, 3));
            self.set_p(1, k, near((p2 + p1 + p0 + q0 + 2) >> 2, p1, 2));
            self.set_p(2, k, near((2 * p3 + 3 * p2 + p1 + p0 + q0 + 4) >> 3, p2, 1));
            self.set_q(0, k, near((p1 + 2 * (p0 + q0 + q1) + q2 + 4) >> 3, q0, 3));
            self.set_q(1, k, near((p0 + q0 + q1 + q2 + 2) >> 2, q1, 2));
            self.set_q(2, k, near((p0 + q0 + q1 + 3 * q2 + 2 * q3 + 4) >> 3, q2, 1))
        }
    }
    fn weak(&mut self, more: [bool; 2]) {
        let (tc, top) = (self.tc, self.top);
        for k in 0..4 {
            let [p0, p1, p2] = std::array::from_fn(|i| self.p(i, k));
            let [q0, q1, q2] = std::array::from_fn(|i| self.q(i, k));
            let d = (9 * (q0 - p0) - 3 * (q1 - p1) + 8) >> 4;
            if d.abs() >= tc * 10 {
                continue;
            }
            let d = d.clamp(-tc, tc);
            let half = tc >> 1;
            self.set_p(0, k, (p0 + d).clamp(0, top));
            self.set_q(0, k, (q0 - d).clamp(0, top));
            if more[0] {
                let v = ((((p2 + p0 + 1) >> 1) - p1 + d) >> 1).clamp(-half, half);
                self.set_p(1, k, (p1 + v).clamp(0, top))
            }
            if more[1] {
                let v = ((((q2 + q0 + 1) >> 1) - q1 - d) >> 1).clamp(-half, half);
                self.set_q(1, k, (q1 + v).clamp(0, top))
            }
        }
    }
    /// Interpolate from the middle to far samples on both sides.
    fn long(&mut self, np: usize, nq: usize) {
        let weights = |n: usize| -> (&[i32], &[i32]) {
            match n {
                7 => (&[59, 50, 41, 32, 23, 14, 5], &[6, 5, 4, 3, 2, 1, 1]),
                5 => (&[58, 45, 32, 19, 6], &[6, 5, 4, 3, 2]),
                _ => (&[53, 32, 11], &[6, 4, 2]),
            }
        };
        for k in 0..4 {
            let p: [i32; 8] = std::array::from_fn(|i| if i <= np { self.p(i, k) } else { 0 });
            let q: [i32; 8] = std::array::from_fn(|i| if i <= nq { self.q(i, k) } else { 0 });
            let sum = |v: &[i32; 8], n: usize| v[..n].iter().sum::<i32>();
            let middle = match (np, nq) {
                (5, 5) => (sum(&p, 5) + sum(&p, 3) + sum(&q, 5) + sum(&q, 3) + 8) >> 4,
                (7, 7) => (sum(&p, 7) + p[0] + sum(&q, 7) + q[0] + 8) >> 4,
                (5, 7) | (7, 5) => (sum(&p, 6) + sum(&p, 2) + sum(&q, 6) + sum(&q, 2) + 8) >> 4,
                (3, 7) => (2 * (sum(&p, 3) + q[0]) + p[0] + p[1] + sum(&q, 7) - q[0] + 8) >> 4,
                (7, 3) => (2 * (sum(&q, 3) + p[0]) + q[0] + q[1] + sum(&p, 7) - p[0] + 8) >> 4,
                _ => (sum(&p, 4) + sum(&q, 4) + 4) >> 3,
            };
            let mix = |v: &[i32; 8], n: usize| {
                let far = (v[n] + v[n - 1] + 1) >> 1;
                let (f, t) = weights(n);
                let mut out = [0; 7];
                for i in 0..n {
                    let limit = (self.tc * t[i]) >> 1;
                    out[i] = ((middle * f[i] + far * (64 - f[i]) + 32) >> 6)
                        .clamp(v[i] - limit, v[i] + limit)
                }
                out
            };
            let (a, b) = (mix(&p, np), mix(&q, nq));
            for (i, v) in a.into_iter().take(np).enumerate() {
                self.set_p(i, k, v)
            }
            for (i, v) in b.into_iter().take(nq).enumerate() {
                self.set_q(i, k, v)
            }
        }
    }
    /// Filter `n` lines of chroma. Long filters cover three samples, but only
    /// one above a row of tree blocks.
    fn chroma(&mut self, beta: i32, long: bool, border: bool, n: usize) {
        let tc = self.tc;
        let far = if border { 1 } else { 3 };
        let long = long && {
            let mut d = [0; 2];
            for (i, k) in [0, n - 1].into_iter().enumerate() {
                let p2 = self.p(2.min(far), k);
                d[i] = (p2 - 2 * self.p(1, k) + self.p(0, k)).abs()
                    + (self.q(2, k) - 2 * self.q(1, k) + self.q(0, k)).abs()
            }
            d[0] + d[1] < beta
                && [0, n - 1].into_iter().enumerate().all(|(i, k)| {
                    2 * d[i] < beta >> 2
                        && (self.p(far, k) - self.p(0, k)).abs()
                            + (self.q(0, k) - self.q(3, k)).abs()
                            < beta >> 3
                        && (self.p(0, k) - self.q(0, k)).abs() < (5 * tc + 1) >> 1
                })
        };
        for k in 0..n {
            let (p0, p1) = (self.p(0, k), self.p(1, k));
            let (q0, q1) = (self.q(0, k), self.q(1, k));
            if !long {
                let d = ((((q0 - p0) << 2) + p1 - q1 + 4) >> 3).clamp(-tc, tc);
                self.set_p(0, k, (p0 + d).clamp(0, self.top));
                self.set_q(0, k, (q0 - d).clamp(0, self.top));
                continue;
            }
            let near = |v: i32, old: i32| ((v + 4) >> 3).clamp(old - tc, old + tc);
            let (q2, q3) = (self.q(2, k), self.q(3, k));
            if border {
                self.set_p(0, k, near(3 * p1 + 2 * p0 + q0 + q1 + q2, p0));
                self.set_q(0, k, near(2 * p1 + p0 + 2 * q0 + q1 + q2 + q3, q0))
            } else {
                let (p2, p3) = (self.p(2, k), self.p(3, k));
                self.set_p(0, k, near(p3 + p2 + p1 + 2 * p0 + q0 + q1 + q2, p0));
                self.set_p(1, k, near(2 * p3 + p2 + 2 * p1 + p0 + q0 + q1, p1));
                self.set_p(2, k, near(3 * p3 + 2 * p2 + p1 + p0 + q0, p2));
                self.set_q(0, k, near(p2 + p1 + p0 + 2 * q0 + q1 + q2 + q3, q0))
            }
            self.set_q(1, k, near(p1 + p0 + q0 + 2 * q1 + q2 + 2 * q3, q1));
            self.set_q(2, k, near(p0 + q0 + q1 + 2 * q2 + 3 * q3, q2))
        }
    }
}
/// Whether the motion on two sides of an edge differs visibly.
fn moved(c: &Canvas, a: usize, b: usize, slices: [u16; 2], copy: bool) -> bool {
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
        if p[0] != p[1] {
            return p[0].is_some() && far(0, 0) || p[1].is_some() && far(1, 1);
        }
        return (far(0, 0) || far(1, 1)) && (far(0, 1) || far(1, 0));
    }
    if p[0] == q[1] && p[1] == q[0] {
        return p[0].is_some() && far(0, 1) || p[1].is_some() && far(1, 0);
    }
    true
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
                if slice == Canvas::NONE || self.pic.slices[slice as usize].deblock.off {
                    continue;
                }
                let end = (start + size).min(cols);
                // Limits of tiles, slices and subpictures.
                let first = if down {
                    y % size == 0 && !self.joined(block, block - self.pic.ctbs, true)
                } else {
                    start > 0 && !self.joined(block, block - 1, true)
                };
                if down && (first || self.bounds[1].contains(&(4 * y))) {
                    continue;
                }
                for x in start..end {
                    if !down && (x == 0 || x == start && first || self.bounds[0].contains(&(4 * x)))
                    {
                        continue;
                    }
                    self.cell(x, y, down, slice)
                }
            }
        }
    }
    #[inline]
    fn cell(&mut self, x: usize, y: usize, down: bool, slice: u16) {
        let cell = y * self.side.cols + x;
        let bits = self.side.edges[cell] >> down as usize;
        let other = if down {
            cell - self.side.cols
        } else {
            cell - 1
        };
        let at = if down { y } else { x };
        let id = self.side.owner[0][cell];
        if id != Side::NONE {
            let u = &self.side.units[id as usize];
            let inner = at * 4 - if down { u.y } else { u.x } as usize;
            if bits & LEFT != 0 || u.is(Unit::SUBBLOCKS) && inner % 8 == 0 {
                self.luma(cell, other, [x, y], inner, down, slice)
            }
        }
        let far = (8 << if down { self.dy } else { self.dx }) / 4;
        if bits & LEFT_CHROMA != 0 && at.is_multiple_of(far) && self.pic.planes.len() > 1 {
            self.chroma(cell, other, [x, y], down, slice)
        }
    }
    fn luma(
        &mut self,
        cell: usize,
        other: usize,
        [x, y]: [usize; 2],
        inner: usize,
        down: bool,
        slice: u16,
    ) {
        let side = self.side;
        let (q, p) = (side.owner[0][cell], side.owner[0][other]);
        if p == Side::NONE {
            return;
        }
        let same = p == q;
        let (p, q) = (&side.units[p as usize], &side.units[q as usize]);
        let edge = side.edges[cell] >> down as usize & LEFT != 0;
        let (a, b) = (side.blocks[0][other], side.blocks[0][cell]);
        let part = q.is(Unit::SUBBLOCKS) && inner.is_multiple_of(8);
        let row = 1 << (self.s.ctb - 2);
        let before = if down {
            slice_at(self.pic, x / row, (y - 1) / row)
        } else {
            slice_at(self.pic, (x - 1) / row, y / row)
        };
        let strength = if p.is(Unit::DELTA) && q.is(Unit::DELTA) {
            0
        } else if p.mode == INTRA || q.mode == INTRA || p.is(Unit::COMBINED) || q.is(Unit::COMBINED)
        {
            2
        } else {
            (edge && (a | b) & HAS != 0
                || (!same || part)
                    && (p.mode != q.mode
                        || p.mode != PALETTE
                            && moved(self.pic, other, cell, [before, slice], p.mode == COPY)))
                as i32
        };
        if strength == 0 {
            return;
        }
        let shift = 4 * down as usize;
        let (pw, qw) = (a >> shift & 15, b >> shift & 15);
        let length = |w: u16| match () {
            _ if pw <= 2 || qw <= 2 => 1,
            _ if w >= 5 => 7,
            _ => 3,
        };
        let mut n = if edge {
            [length(pw), length(qw)]
        } else {
            [3; 2]
        };
        if inner == 0 {
            if q.is(Unit::SUBBLOCKS) {
                n[1] = n[1].min(5)
            }
            if p.is(Unit::SUBBLOCKS) {
                n[0] = n[0].min(5)
            }
        } else if part {
            let step = if down { side.cols } else { 1 };
            let is = |c: usize| side.edges[c] >> down as usize & LEFT != 0;
            let size = 1 << if down { q.h } else { q.w };
            if edge {
                n = n.map(|n| n.min(5))
            } else if is(cell - step) || is(cell + step) {
                n = [1; 2]
            } else if inner == 8 || inner + 8 == size || is(cell - 2 * step) || is(cell + 2 * step)
            {
                n = [2; 2]
            }
        }
        let plane = &mut self.pic.planes[0];
        let (s, a) = if down {
            (1, plane.stride)
        } else {
            (plane.stride, 1)
        };
        let at = 4 * (y * plane.stride + x);
        let mut quantiser = (p.qp as i32 + q.qp as i32 + 1) >> 1;
        if !self.s.ladf.is_empty() {
            let d = &plane.data;
            let level =
                (d[at] as i32 + d[at - a] as i32 + d[at + 3 * s] as i32 + d[at + 3 * s - a] as i32)
                    >> 2;
            let mut offset = self.s.ladf[0].1;
            for &(bound, v) in &self.s.ladf[1..] {
                if level <= bound {
                    break;
                }
                offset = v
            }
            quantiser += offset
        }
        let d = &self.pic.slices[slice as usize].deblock;
        let depth = self.s.depth;
        let limit = tc(quantiser + 2 * (strength - 1) + 2 * d.tc[0], depth);
        let beta = beta(quantiser + 2 * d.beta[0], depth);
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
        .luma(beta, n[0], n[1], down && y % row == 0)
    }
    fn chroma(&mut self, cell: usize, other: usize, [x, y]: [usize; 2], down: bool, slice: u16) {
        let side = self.side;
        let (q, p) = (side.owner[1][cell], side.owner[1][other]);
        if p == Side::NONE || q == Side::NONE {
            return;
        }
        let (p, q) = (&side.units[p as usize], &side.units[q as usize]);
        if p.is(Unit::DELTA_CHROMA) && q.is(Unit::DELTA_CHROMA) {
            return;
        }
        let (a, b) = (side.blocks[1][other], side.blocks[1][cell]);
        let full =
            p.mode == INTRA || q.mode == INTRA || p.is(Unit::COMBINED) || q.is(Unit::COMBINED);
        let shift = 4 * down as usize;
        let long = a >> shift & 15 >= 3 && b >> shift & 15 >= 3;
        let border = down && (4 * y).is_multiple_of(1 << self.s.ctb);
        let depth = self.s.depth;
        for c in 1..3 {
            let coded = (a | b) & [HAS, HAS_CR][c - 1] != 0;
            let strength = if full { 2 } else { coded as i32 };
            if strength == 0 || strength == 1 && !long {
                continue;
            }
            let quantiser =
                |u: &Unit, v: u16| u.chroma[if v & HAS_JOINT != 0 { 2 } else { c - 1 }] as i32;
            let level = (quantiser(p, a) + quantiser(q, b) + 1) >> 1;
            let d = &self.pic.slices[slice as usize].deblock;
            let limit = tc(level + 2 * (strength - 1) + 2 * d.tc[c], depth);
            let beta = beta(level + 2 * d.beta[c], depth);
            if limit == 0 {
                continue;
            }
            let plane = &mut self.pic.planes[c];
            let (s, a) = if down {
                (1, plane.stride)
            } else {
                (plane.stride, 1)
            };
            let at = (4 * y >> self.dy) * plane.stride + (4 * x >> self.dx);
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
                long,
                border,
                4 >> if down { self.dx } else { self.dy },
            )
        }
    }
}
fn slice_at(c: &Canvas, x: usize, y: usize) -> u16 {
    c.slice[y * c.ctbs + x]
}
