// Prediction of inter units from reference pictures and of copies from the
// current picture, H.266 8.5.3, 8.5.6, 8.5.7 and 8.6.3.
use super::{inter::*, intra::*, samples::*, tree::*, unit::*, *};
use crate::simd::vectorized;
/// Weight of the second of two predictions in eighths.
const WEIGHTS: [i32; 5] = [4, 5, 3, 10, -2];
impl Worker<'_> {
    /// Predict a unit with motion.
    pub fn predict_unit(&mut self, u: &Cu) {
        match self.plan {
            Plan::Copy(v) => return self.copy_samples(u, v),
            Plan::Whole {
                motion,
                refine,
                flow,
            } => self.predict_whole(u, motion, refine, flow),
            Plan::Blocks => {
                for y in (u.y..u.y + u.h).step_by(8) {
                    for x in (u.x..u.x + u.w).step_by(8) {
                        let m = self.pic.motion[self.side.cell(x, y)];
                        self.predict_all(u, [x, y, 8, 8], &m)
                    }
                }
            }
            Plan::Affine { points, motion } => self.predict_affine(u, &points, &motion),
            Plan::Wedge { parts, line } => self.predict_wedge(u, &parts, line),
        }
        if let Some(c) = self.curve {
            let p = &mut self.pic.planes[0];
            for row in p.data[u.y * p.stride + u.x..]
                .chunks_mut(p.stride)
                .take(u.h)
            {
                for v in &mut row[..u.w] {
                    *v = c.forward[*v as usize]
                }
            }
        }
        if u.unit.is(Unit::COMBINED) {
            self.combine(u)
        }
    }
    fn parts(&self) -> std::ops::Range<usize> {
        0..self.pic.planes.len()
    }
    /// Area of a component that belongs to an area of luma samples.
    fn scale(&self, c: usize, [x, y, w, h]: [usize; 4]) -> [usize; 4] {
        if c == 0 {
            [x, y, w, h]
        } else {
            let (dx, dy) = (self.dx, self.dy);
            [x >> dx, y >> dy, w >> dx, h >> dy]
        }
    }
    /// Read one component for the lists that a motion uses.
    fn fetch(&mut self, m: &Motion, c: usize, area: [usize; 4], r: Request) {
        for l in 0..2 {
            if let Ok(i) = usize::try_from(m.refs[l]) {
                let t = &self.refs.list[l][i];
                self.reader.block(t, c, area, m.v[l], r, &mut self.room, l)
            }
        }
    }
    /// Write the predictions of one component that were read before.
    fn write(&mut self, u: &Cu, m: &Motion, c: usize, [x, y, w, h]: [usize; 4]) {
        let depth = self.s.depth;
        let shift = 14 - depth as u32;
        let most = (1 << depth) - 1;
        let plane = &mut self.pic.planes[c];
        let out = &mut plane.data[y * plane.stride + x..];
        let stride = plane.stride;
        let [a, b] = &*self.room.mid;
        let both = m.both();
        let explicit = match &self.sh.weights {
            Some(k) if !both || m.weight == 0 => Some(k),
            _ => None,
        };
        let mut mix = Mix {
            weights: [1; 2],
            add: 1 << (shift - 1),
            shift,
            offset: 0,
            most,
        };
        if let Some(k) = explicit {
            let denom = k.denom[(c > 0) as usize] as u32;
            let get = |l: usize| -> (i32, i32) {
                let w = usize::try_from(m.refs[l])
                    .ok()
                    .and_then(|i| k.list[l].get(i));
                w.map_or((1 << denom, 0), |w| {
                    (w.scale[c], w.offset[c] << (depth - 8))
                })
            };
            mix.shift += denom;
            if both {
                let ((p, o), (q, n)) = (get(0), get(1));
                mix.weights = [p, q];
                mix.add = (o + n + 1) << mix.shift;
                mix.shift += 1;
                return weighted(out, stride, a, b, w, h, mix);
            }
            let (p, o) = get((m.refs[0] < 0) as usize);
            mix.weights = [p; 2];
            mix.add = 1 << (mix.shift - 1);
            mix.offset = o
        }
        if !both {
            return single(out, stride, if m.refs[0] >= 0 { a } else { b }, w, h, mix);
        }
        if m.weight == 0 || u.unit.is(Unit::COMBINED) {
            mix.add = 1 << shift;
            mix.shift = shift + 1;
            return average(out, stride, a, b, w, h, mix);
        }
        let q = WEIGHTS[m.weight as usize];
        mix.weights = [8 - q, q];
        mix.add = 1 << (shift + 2);
        mix.shift = shift + 3;
        weighted(out, stride, a, b, w, h, mix)
    }
    /// Predict all components of an area with one motion.
    fn predict_all(&mut self, u: &Cu, area: [usize; 4], m: &Motion) {
        for c in self.parts() {
            let area = self.scale(c, area);
            let r = Request {
                half: m.half,
                ..Default::default()
            };
            self.fetch(m, c, area, r);
            self.write(u, m, c, area)
        }
    }
    /// Whether the references lie equally far on both sides and nothing else
    /// tells them apart.
    fn balanced(&self, u: &Cu, m: &Motion) -> bool {
        if !m.both() || u.w < 8 || u.h < 8 || u.w * u.h < 128 || m.weight != 0 {
            return false;
        }
        let t: [&Target; 2] = std::array::from_fn(|l| &self.refs.list[l][m.refs[l] as usize]);
        let plain = |t: &Target| !t.long && !t.other;
        self.pic.poc - t[0].poc == t[1].poc - self.pic.poc
            && t.iter().all(|t| plain(t))
            && !self.weighted(m)
    }
    fn predict_whole(&mut self, u: &Cu, m: Motion, refine: bool, flow: bool) {
        let balanced = (refine || flow) && self.balanced(u, &m);
        let refine = refine && balanced && self.h.dmvr;
        let flow = flow && balanced && self.h.bdof;
        if !refine && !flow {
            return self.predict_all(u, u.area(), &m);
        }
        let (w, h) = (u.w.min(16), u.h.min(16));
        for y in (u.y..u.y + u.h).step_by(16) {
            for x in (u.x..u.x + u.w).step_by(16) {
                let area = [x, y, w, h];
                let mut fine = m;
                let mut flow = flow;
                let mut moved = false;
                if refine {
                    let mut sides = [[0; SIDE * 20]; 2];
                    for (l, out) in sides.iter_mut().enumerate() {
                        let t = &self.refs.list[l][m.refs[l] as usize];
                        self.reader.rough(t, area, m.v[l], &mut self.room, out)
                    }
                    let (d, sum) = search(&sides[0], &sides[1], w, h);
                    fine.v = [(m.v[0] + d).clip(), (m.v[1] - d).clip()];
                    flow &= sum >= 2 * (w * h) as u32;
                    moved = d != Vector::ZERO;
                    if moved {
                        self.side.refined.push((area, fine.v))
                    }
                }
                // The search has not read more than the vectors sent need.
                for l in 0..2 {
                    let t = &self.refs.list[l][m.refs[l] as usize];
                    let r = Request {
                        half: m.half,
                        ring: flow,
                        before: moved.then_some(m.v[l]),
                        ..Default::default()
                    };
                    self.reader
                        .block(t, 0, area, fine.v[l], r, &mut self.room, l)
                }
                if flow {
                    let p = &mut self.pic.planes[0];
                    let [a, b] = &*self.room.mid;
                    let out = &mut p.data[y * p.stride + x..];
                    follow(out, p.stride, a, b, w, h, self.s.depth)
                } else {
                    self.write(u, &m, 0, area)
                }
                if refine {
                    for c in 1..self.parts().end {
                        let area = self.scale(c, area);
                        for l in 0..2 {
                            let t = &self.refs.list[l][m.refs[l] as usize];
                            let r = Request {
                                before: moved.then_some(m.v[l]),
                                ..Default::default()
                            };
                            self.reader
                                .block(t, c, area, fine.v[l], r, &mut self.room, l)
                        }
                        self.write(u, &m, c, area)
                    }
                }
            }
        }
        if !refine {
            for c in 1..self.parts().end {
                let area = self.scale(c, u.area());
                self.fetch(&m, c, area, Default::default());
                self.write(u, &m, c, area)
            }
        }
    }
    fn predict_affine(&mut self, u: &Cu, points: &Points, motion: &Motion) {
        let deltas: [_; 2] = std::array::from_fn(|l| self.refinement(u, points, motion, l));
        for y in (u.y..u.y + u.h).step_by(4) {
            for x in (u.x..u.x + u.w).step_by(4) {
                let m = self.pic.motion[self.side.cell(x, y)];
                let area = [x, y, 4, 4];
                for (l, d) in deltas.iter().enumerate() {
                    let Ok(i) = usize::try_from(m.refs[l]) else {
                        continue;
                    };
                    let t = &self.refs.list[l][i];
                    let r = Request {
                        affine: true,
                        ring: d.is_some(),
                        ..Default::default()
                    };
                    self.reader.block(t, 0, area, m.v[l], r, &mut self.room, l);
                    if let Some(d) = d {
                        bend(&mut self.room.mid[l], d, self.s.depth)
                    }
                }
                self.write(u, &m, 0, area)
            }
        }
        if self.parts().end == 1 {
            return;
        }
        // Chroma blocks of 4x4 samples share the mean of two vectors.
        let (w, h) = (4 << self.dx, 4 << self.dy);
        for y in (u.y..u.y + u.h).step_by(h) {
            for x in (u.x..u.x + u.w).step_by(w) {
                let mut m = self.pic.motion[self.side.cell(x, y)];
                if self.dx + self.dy > 0 {
                    let o = self.pic.motion[self.side.cell(x + w - 4, y + h - 4)];
                    for (v, o) in m.v.iter_mut().zip(o.v) {
                        *v = (*v + o).map(|v| (v + 1 - (v >= 0) as i32) >> 1)
                    }
                }
                for c in 1..3 {
                    let area = self.scale(c, [x, y, w, h]);
                    self.fetch(&m, c, area, Default::default());
                    self.write(u, &m, c, area)
                }
            }
        }
    }
    fn predict_wedge(&mut self, u: &Cu, parts: &[Motion; 2], line: (usize, usize)) {
        let (x0, y0) = shift(line, u.w as i32, u.h as i32);
        let (cos, sin) = (COSINES[line.0], COSINES[(line.0 + 8) % 32]);
        let sign = if (13..=27).contains(&line.0) { -1 } else { 1 };
        for c in self.parts() {
            let area = self.scale(c, u.area());
            for (k, m) in parts.iter().enumerate() {
                let l = (m.refs[0] < 0) as usize;
                let t = &self.refs.list[l][m.refs[l] as usize];
                self.reader
                    .block(t, c, area, m.v[l], Default::default(), &mut self.room, k)
            }
            let (dx, dy) = if c == 0 { (0, 0) } else { (self.dx, self.dy) };
            let start = (2 * x0 + 1) * cos + (2 * y0 + 1) * sin;
            let e = Edge {
                start: 32 + sign * start,
                across: sign * (cos << (dx + 1)),
                down: sign * (sin << (dy + 1)),
            };
            let [x, y, w, h] = area;
            let p = &mut self.pic.planes[c];
            let [a, b] = &*self.room.mid;
            let out = &mut p.data[y * p.stride + x..];
            wedge(out, p.stride, a, b, w, h, e, self.s.depth)
        }
    }
    /// Mix the prediction with one from neighbouring samples.
    fn combine(&mut self, u: &Cu) {
        let (x, y) = (u.x as isize, u.y as isize);
        let (w, h) = (u.w as isize, u.h as isize);
        let near = [(x - 1, y + h - 1), (x + w - 1, y - 1)];
        let intra =
            |&(x, y): &(isize, isize)| self.neighbour(x, y, 0).is_some_and(|u| u.mode == INTRA);
        let k = 1 + near.iter().filter(|p| intra(p)).count() as u32;
        for c in self.parts() {
            let [x, y, w, h] = self.scale(c, u.area());
            if w < 4 {
                continue;
            }
            let mut b = self.border(c, [x, y, w, h], (2 * w, 2 * h), 0);
            let shape = Shape {
                w,
                h,
                mode: PLANAR,
                luma: c == 0,
                part: false,
                delta: false,
                depth: self.s.depth,
            };
            let mut t = [0u16; 64 * 64];
            predict(&mut b, &shape, &mut t, w);
            let p = &mut self.pic.planes[c];
            let rows = p.data[y * p.stride + x..].chunks_mut(p.stride);
            for (o, t) in rows.zip(t.chunks_exact(w)).take(h) {
                for (o, &t) in o[..w].iter_mut().zip(t) {
                    *o = ((k * t as u32 + (4 - k) * *o as u32 + 2) >> 2) as u16
                }
            }
        }
    }
    /// Copy a block from the current picture. The format describes this with
    /// a buffer of a few tree blocks, in which positions wrap around.
    fn copy_samples(&mut self, u: &Cu, v: Vector) {
        let last = if u.tree == Tree::Single {
            self.parts().end
        } else {
            1
        };
        for c in 0..last {
            let [x, y, w, h] = self.scale(c, u.area());
            let (dx, dy) = if c == 0 { (0, 0) } else { (self.dx, self.dy) };
            let part = 64.min(1 << self.s.ctb) as i32;
            let (across, down) = (part >> dx, part >> dy);
            let from = [
                (u.x as i32 + (v.x >> 4)) >> dx,
                (u.y as i32 + (v.y >> 4)) >> dy,
            ];
            // Each part of the buffer may come from another tree block.
            let mut j = 0;
            while j < h as i32 {
                let sy = from[1] + j;
                let rows = (down - (sy & (down - 1))).min(h as i32 - j);
                let mut i = 0;
                while i < w as i32 {
                    let sx = from[0] + i;
                    let columns = (across - (sx & (across - 1))).min(w as i32 - i);
                    let place = [x + i as usize, y + j as usize];
                    let size = (columns as usize, rows as usize);
                    self.copy_part(u, c, [sx << dx, sy << dy], place, size);
                    i += columns
                }
                j += rows
            }
        }
    }
    fn copy_part(
        &mut self,
        u: &Cu,
        c: usize,
        from: [i32; 2],
        to: [usize; 2],
        size: (usize, usize),
    ) {
        let ctb = self.s.ctb;
        let (dx, dy) = if c == 0 { (0, 0) } else { (self.dx, self.dy) };
        let wide = (256 * 128) >> ctb;
        let part = 64.min(1 << ctb) - 1;
        let right = ((u.x >> ctb) + 1) << ctb;
        // The latest place in this row of tree blocks with this position.
        let back = (right as i32 - 1 - from[0]).rem_euclid(wide as i32) as usize;
        let row = (u.y >> ctb << ctb) + (from[1] & ((1 << ctb) - 1)) as usize;
        let Some(mut x) = (right - 1).checked_sub(back) else {
            return;
        };
        if x >> ctb == u.x >> ctb {
            // Before anything of this part is decoded the buffer still has
            // samples from further back.
            let (a, b) = (x & !part, row & !part);
            let begun = (a, b) == (u.x & !part, u.y & !part)
                || a < self.p.w
                    && b < self.p.h
                    && self.side.owner[0][self.side.cell(a, b)] != Side::NONE;
            if !begun {
                let Some(v) = x.checked_sub(wide) else {
                    return;
                };
                x = v
            }
        }
        let (x, y) = (x >> dx, row >> dy);
        let (w, h) = size;
        let p = &mut self.pic.planes[c];
        if x + w > p.w || y + h > p.h {
            return;
        }
        let mut line = [0u16; 64];
        for k in 0..h {
            let at = (y + k) * p.stride + x;
            line[..w].copy_from_slice(&p.data[at..at + w]);
            p.data[(to[1] + k) * p.stride + to[0]..][..w].copy_from_slice(&line[..w])
        }
    }
}
vectorized! {
    /// Find the offset at which two predictions agree best, H.266 8.5.3, in
    /// sixteenths of a sample, and how much they differ there.
    fn search(a: &Rough, b: &Rough, w: usize, h: usize) -> (Vector, u32) {
        let at = |dx: i32, dy: i32| {
            let p = ((2 + dy) * SIDE as i32 + 2 + dx) as usize;
            let q = ((2 - dy) * SIDE as i32 + 2 - dx) as usize;
            if w == 8 {
                differ::<8>(&a[p..], &b[q..], h)
            } else {
                differ::<16>(&a[p..], &b[q..], h)
            }
        };
        let middle = at(0, 0);
        let middle = middle - (middle >> 2);
        if middle < (w * h) as u32 {
            return (Vector::ZERO, middle);
        }
        let mut sums = [[0u32; 5]; 5];
        let (mut best, mut place) = (middle, (0i32, 0i32));
        for y in -2..=2 {
            for x in -2..=2 {
                let sum = if (x, y) == (0, 0) { middle } else { at(x, y) };
                sums[(y + 2) as usize][(x + 2) as usize] = sum;
                if sum < best {
                    best = sum;
                    place = (x, y)
                }
            }
        }
        let (x, y) = place;
        let mut v = Vector { x: 16 * x, y: 16 * y };
        if x.abs() < 2 && y.abs() < 2 {
            let get = |x: i32, y: i32| sums[(y + 2) as usize][(x + 2) as usize] as i32;
            v.x += vertex([get(x - 1, y), best as i32, get(x + 1, y)]);
            v.y += vertex([get(x, y - 1), best as i32, get(x, y + 1)])
        }
        (v, best)
    }
}
/// Sum of differences of every second row, of samples with ten bits.
#[inline(always)]
fn differ<const N: usize>(a: &[i16], b: &[i16], h: usize) -> u32 {
    let mut sums = [0u16; N];
    for y in (0..h).step_by(2) {
        let (p, q) = (&a[y * SIDE..][..N], &b[y * SIDE..][..N]);
        for i in 0..N {
            sums[i] += (p[i] - q[i]).unsigned_abs()
        }
    }
    sums.iter().map(|&v| v as u32).sum()
}
/// Lowest point of a parabola through three values around the smallest one.
fn vertex([a, b, c]: [i32; 3]) -> i32 {
    let bend = a + c - 2 * b;
    if bend == 0 {
        0
    } else if a == b {
        -8
    } else if c == b {
        8
    } else {
        let d = a - c;
        d.signum() * (8 * d.abs() / bend)
    }
}
wide! {
    /// Join two predictions of up to 16x16 samples with corrections for the
    /// motion between them, H.266 8.5.6.5.
    fn follow(
        plane: &mut [u16], stride: usize, a: &Samples, b: &Samples, w: usize, h: usize,
        depth: usize,
    ) {
        const N: usize = 18;
        // Sums of the slopes, their differences, and difference of the
        // samples, with the outer samples repeated.
        let mut t = [[[0i16; N]; N]; 5];
        for y in 1..=h {
            let row = |s: &[i16; ROW * 130], y: usize| -> [i16; N] {
                s[y * ROW..][..N].try_into().unwrap()
            };
            let slopes = |s: &[i16; ROW * 130]| {
                let (up, line, down) = (row(s, y - 1), row(s, y), row(s, y + 1));
                let mut g = [[0i16; N]; 2];
                for x in 1..N - 1 {
                    g[0][x] = (line[x + 1] >> 6) - (line[x - 1] >> 6);
                    g[1][x] = (down[x] >> 6) - (up[x] >> 6)
                }
                (g, line)
            };
            let ((g, p), (k, q)) = (slopes(a), slopes(b));
            for x in 1..N - 1 {
                t[0][y][x] = (g[0][x] + k[0][x]) >> 1;
                t[1][y][x] = (g[1][x] + k[1][x]) >> 1;
                t[2][y][x] = g[0][x] - k[0][x];
                t[3][y][x] = g[1][x] - k[1][x];
                t[4][y][x] = (p[x] >> 4) - (q[x] >> 4)
            }
        }
        for k in [0, 1, 4] {
            let t = &mut t[k];
            for row in &mut t[1..=h] {
                row[0] = row[1];
                row[w + 1] = row[w]
            }
            t[0] = t[1];
            t[h + 1] = t[h]
        }
        let shift = 15 - depth as u32;
        let add = (1 << (shift - 1)) + 2 * BIAS;
        let most = (1 << depth) - 1;
        for by in (0..h).step_by(4) {
            for bx in (0..w).step_by(4) {
                let mut s = [0i32; 5];
                for y in by..by + 6 {
                    let get = |k: usize| -> [i16; 6] { t[k][y][bx..bx + 6].try_into().unwrap() };
                    let (gx, gy, d) = (get(0), get(1), get(4));
                    for i in 0..6 {
                        let (x, y, d) = (gx[i] as i32, gy[i] as i32, d[i] as i32);
                        s[0] += x.abs();
                        s[1] += y.abs();
                        s[2] += y.signum() * x;
                        s[3] -= x.signum() * d;
                        s[4] -= y.signum() * d
                    }
                }
                let mut v = [0; 2];
                if s[0] > 0 {
                    v[0] = ((s[3] << 2) >> s[0].ilog2()).clamp(-15, 15)
                }
                if s[1] > 0 {
                    let rest = (s[4] << 2) - ((v[0] * s[2]) >> 1);
                    v[1] = (rest >> s[1].ilog2()).clamp(-15, 15)
                }
                for y in by..by + 4 {
                    let at = (y + 1) * ROW + bx + 1;
                    let (p, q) = (&a[at..at + 4], &b[at..at + 4]);
                    let out = &mut plane[y * stride + bx..][..4];
                    for x in 0..4 {
                        let (dx, dy) = (t[2][y + 1][bx + x + 1], t[3][y + 1][bx + x + 1]);
                        let o = v[0] * dx as i32 + v[1] * dy as i32;
                        let v = (p[x] as i32 + q[x] as i32 + add + o) >> shift;
                        out[x] = v.clamp(0, most) as u16
                    }
                }
            }
        }
    }
}
/// Correct a block of 4x4 samples for the vectors inside it, H.266 8.5.6.4.
fn bend(s: &mut Samples, d: &[[Vector; 4]; 4], depth: usize) {
    let limit = 1 << 13.max(depth + 1);
    let mut out = [[0i16; 4]; 4];
    for (y, row) in out.iter_mut().enumerate() {
        let at = ONE + y * ROW;
        let line = &s[at - ROW - 1..at + ROW + 5];
        for (x, o) in row.iter_mut().enumerate() {
            let i = ROW + 1 + x;
            let gx = (line[i + 1] >> 6) as i32 - (line[i - 1] >> 6) as i32;
            let gy = (line[i + ROW] >> 6) as i32 - (line[i - ROW] >> 6) as i32;
            let v = gx * d[y][x].x + gy * d[y][x].y;
            *o = (line[i] as i32 + v.clamp(-limit, limit - 1)) as i16
        }
    }
    for (y, row) in out.iter().enumerate() {
        s[ONE + y * ROW..][..4].copy_from_slice(row)
    }
}
#[test]
fn parabolas() {
    assert_eq!(vertex([10, 4, 10]), 0);
    assert_eq!(vertex([4, 4, 9]), -8);
    assert_eq!(vertex([9, 4, 4]), 8);
    assert_eq!(vertex([20, 4, 8]), 4);
}
#[test]
fn searching_finds_a_shift() {
    // A ramp whose second view is moved by two samples.
    let mut a = [0; SIDE * 20];
    let mut b = [0; SIDE * 20];
    for i in 0..a.len() {
        let (x, y) = ((i % SIDE) as i32, (i / SIDE) as i32);
        let f = |x: i32| ((x * x * 7 + y * 31) % 512) as i16;
        a[i] = f(x);
        b[i] = f(x + 2)
    }
    let (v, sum) = search(&a, &b, 16, 16);
    assert_eq!(((v.x + 4) >> 4, v.y, sum), (1, 0, 0));
}
