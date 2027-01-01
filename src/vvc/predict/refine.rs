//! Block refinement, affine and geometric motion compensation.
use super::*;
impl Worker<'_> {
    /// Whether the two references have equal distance and weighting.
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
    fn refinements(&self, u: &Cu, m: Motion, refine: bool, flow: bool) -> (bool, bool) {
        let balanced = (refine || flow) && self.balanced(u, &m);
        let refine = refine && balanced && self.h.dmvr;
        let flow = flow && balanced && self.h.bdof;
        (refine, flow)
    }
    pub(super) fn predict_whole(&mut self, u: &Cu, m: Motion, refine: bool, flow: bool) {
        let (refine, flow) = self.refinements(u, m, refine, flow);
        if !refine && !flow {
            return self.predict_all(u, u.area(), &m);
        }
        let (w, h) = (u.w.min(16), u.h.min(16));
        for y in (u.y..u.y + u.h).step_by(16) {
            for x in (u.x..u.x + u.w).step_by(16) {
                let area = [x, y, w, h];
                self.refine_area(u, m, area, (refine, flow))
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
    fn refine_area(&mut self, u: &Cu, m: Motion, area: [usize; 4], (refine, flow): (bool, bool)) {
        let [x, y, w, h] = area;
        let (fine, flow, moved) = self.adjust(m, area, refine, flow);
        self.read_refined(0, area, (m, fine), (moved, flow));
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
                self.read_refined(c, area, (m, fine), (moved, false));
                self.write(u, &m, c, area)
            }
        }
    }
    fn adjust(
        &mut self,
        m: Motion,
        area: [usize; 4],
        refine: bool,
        flow: bool,
    ) -> (Motion, bool, bool) {
        let [_, _, w, h] = area;
        let mut fine = m;
        let mut flow = flow;
        let mut moved = false;
        if refine {
            let mut sides = [[0; SIDE * 20]; 2];
            for (l, out) in sides.iter_mut().enumerate() {
                let t = &self.refs.list[l][m.refs[l] as usize];
                self.reader.rough(t, area, m.v[l], (&mut self.room, out))
            }
            let (d, sum) = search(&sides[0], &sides[1], w, h);
            fine.v = [(m.v[0] + d).clip(), (m.v[1] - d).clip()];
            flow &= sum >= 2 * (w * h) as u32;
            moved = d != Vector::ZERO;
            if moved {
                self.side.refined.push((area, fine.v))
            }
        }
        (fine, flow, moved)
    }
    fn read_refined(
        &mut self,
        c: usize,
        area: [usize; 4],
        (m, fine): (Motion, Motion),
        (moved, flow): (bool, bool),
    ) {
        // The search has not read more than the vectors sent need.
        for l in 0..2 {
            let t = &self.refs.list[l][m.refs[l] as usize];
            let r = Request {
                half: c == 0 && m.half,
                ring: flow,
                before: moved.then_some(m.v[l]),
                ..Default::default()
            };
            self.reader
                .block((t, c), area, (fine.v[l], r), (&mut self.room, l))
        }
    }
    pub(super) fn predict_affine(&mut self, u: &Cu, points: &Points, motion: &Motion) {
        let deltas: [_; 2] = std::array::from_fn(|l| self.refinement(u, points, motion, l));
        for y in (u.y..u.y + u.h).step_by(4) {
            for x in (u.x..u.x + u.w).step_by(4) {
                let m = self.pic.motion[self.side.cell(x, y)];
                let area = [x, y, 4, 4];
                self.affine_luma(m, area, &deltas);
                self.write(u, &m, 0, area)
            }
        }
        if self.parts().end == 1 {
            return;
        }
        self.affine_chroma(u)
    }
    fn affine_luma(&mut self, m: Motion, area: [usize; 4], deltas: &[Option<[[Vector; 4]; 4]>; 2]) {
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
            self.reader
                .block((t, 0), area, (m.v[l], r), (&mut self.room, l));
            if let Some(d) = d {
                bend(&mut self.room.mid[l], d, self.s.depth)
            }
        }
    } // Chroma blocks of 4x4 samples share the mean of two vectors.
    fn affine_chroma(&mut self, u: &Cu) {
        let (w, h) = (4 << self.dx, 4 << self.dy);
        for y in (u.y..u.y + u.h).step_by(h) {
            for x in (u.x..u.x + u.w).step_by(w) {
                let mut m = self.pic.motion[self.side.cell(x, y)];
                self.mean_vector(&mut m, x + w - 4, y + h - 4);
                for c in 1..3 {
                    let area = self.scale(c, [x, y, w, h]);
                    self.fetch(&m, c, area, Default::default());
                    self.write(u, &m, c, area)
                }
            }
        }
    }
    fn mean_vector(&self, m: &mut Motion, x: usize, y: usize) {
        if self.dx + self.dy > 0 {
            let o = self.pic.motion[self.side.cell(x, y)];
            for (v, o) in m.v.iter_mut().zip(o.v) {
                *v = (*v + o).map(|v| (v + 1 - (v >= 0) as i32) >> 1)
            }
        }
    }
    pub(super) fn predict_wedge(&mut self, u: &Cu, parts: &[Motion; 2], line: (usize, usize)) {
        let (x0, y0) = shift(line, u.w as i32, u.h as i32);
        let (cos, sin) = (COSINES[line.0], COSINES[(line.0 + 8) % 32]);
        let sign = if (13..=27).contains(&line.0) { -1 } else { 1 };
        for c in self.parts() {
            let area = self.scale(c, u.area());
            for (k, m) in parts.iter().enumerate() {
                let l = (m.refs[0] < 0) as usize;
                let t = &self.refs.list[l][m.refs[l] as usize];
                self.reader.block(
                    (t, c),
                    area,
                    (m.v[l], Default::default()),
                    (&mut self.room, k),
                )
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
            wedge(out, p.stride, a, b, (w, h), e, self.s.depth)
        }
    }
}
