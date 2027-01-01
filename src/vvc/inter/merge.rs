//! Merge candidates and the motion refinements applied to them.
use super::*;
impl Worker<'_> {
    pub(super) fn merge_unit(&mut self, u: &mut Cu, skip: bool) {
        let (w, h) = (u.w, u.h);
        let s = self.s;
        let subblocks = match s.affine {
            true => s.subblock_merge,
            false => (s.sbtmvp && self.h.temporal) as usize,
        };
        if subblocks > 0 && w.min(h) >= 8 && self.c.bin(SUBBLOCK + self.varied(u)) {
            let index = self.c.index(subblocks - 1, SUBBLOCK_INDEX);
            return self.merge_subblocks(u, index, subblocks);
        }
        self.merge_regular(u, skip)
    }
    fn alternate_modes(&self, u: &Cu, skip: bool) -> (bool, bool) {
        let (w, h) = (u.w, u.h);
        let s = self.s;
        let small = w < 128 && h < 128;
        let combine = s.ciip && !skip && small && w * h >= 64;
        let wedge = s.gpm && small && self.sh.kind == B && w.min(h) >= 8 && w < 8 * h && h < 8 * w;
        (combine, wedge)
    }
    fn merge_regular(&mut self, u: &mut Cu, skip: bool) {
        let (combine, wedge) = self.alternate_modes(u, skip);
        if (combine || wedge) && !self.c.bin(REGULAR + !skip as usize) {
            return if combine && (!wedge || self.c.bin(CIIP)) {
                u.unit.flags |= Unit::COMBINED;
                u.mode = intra::PLANAR;
                let m = self.merged(u);
                self.whole(u, m, false, false)
            } else {
                self.merge_wedge(u)
            };
        }
        if self.s.mmvd && self.c.bin(MMVD) {
            let m = self.merge_difference(u);
            return self.whole(u, m, false, true);
        }
        let m = self.merged(u);
        self.whole(u, m, true, true)
    }
    /// Take over the motion that an index selects.
    fn merged(&mut self, u: &Cu) -> Motion {
        let index = self.c.index(self.s.merge - 1, MERGE_INDEX);
        let mut m = self.candidates(u, index)[index];
        m.restrict(u.w, u.h);
        m
    }
    /// How many neighbours have motion that varies inside them.
    pub(super) fn varied(&self, u: &Cu) -> usize {
        let (x, y) = (u.x as isize, u.y as isize);
        [(x - 1, y), (x, y - 1)]
            .iter()
            .filter(|(x, y)| {
                self.neighbour(*x, *y, 0)
                    .is_some_and(|u| u.is(Unit::SUBBLOCKS))
            })
            .count()
    }
    /// Add an offset to a motion, scaled by the distances of its pictures,
    /// H.266 8.5.2.7.
    fn moved(&self, m: &mut Motion, v: Vector) {
        if !m.both() {
            let l = (m.refs[1] >= 0) as usize;
            m.v[l] = (m.v[l] + v).clip();
            return;
        }
        let t: [&Target; 2] = std::array::from_fn(|l| &self.refs.list[l][m.refs[l] as usize]);
        let d = t.map(|t| self.pic.poc - t.poc);
        let mut add = [v; 2];
        if d[0] != d[1] {
            let far = (d[0].abs() < d[1].abs()) as usize;
            add[1 - far] = if !t[0].long && !t[1].long {
                v.stretch(d[1 - far], d[far])
            } else if d[0].signum() == d[1].signum() {
                v
            } else {
                v.map(|v| -v)
            }
        }
        for (v, a) in m.v.iter_mut().zip(add) {
            *v = (*v + a).clip()
        }
    }
    fn merge_wedge(&mut self, u: &mut Cu) {
        let line = partition(self.c.raw(6) as usize);
        let most = self.s.gpm_merge;
        let a = self.c.index(most - 1, MERGE_INDEX);
        let b = self.c.index(most - 2, MERGE_INDEX);
        let b = b + (b >= a) as usize;
        let list = self.candidates(u, a.max(b));
        // The lists take turns so that the parts use different ones.
        let parts = [a, b].map(|i| {
            let m = &list[i];
            let l = if m.refs[i & 1] >= 0 {
                i & 1
            } else {
                1 - (i & 1)
            };
            let mut p = Motion::INTRA;
            p.v[l] = m.v[l];
            p.refs[l] = m.refs[l];
            p
        });
        self.store_wedge(u, parts, line)
    }
    fn store_wedge(&mut self, u: &Cu, parts: [Motion; 2], line: (usize, usize)) {
        let (x0, y0) = shift(line, u.w as i32, u.h as i32);
        let (cos, sin) = (COSINES[line.0], COSINES[(line.0 + 8) % 32]);
        let turned = (13..=27).contains(&line.0);
        let mixed = mixed_motion(parts);
        for y in (0..u.h).step_by(4) {
            for x in (0..u.w).step_by(4) {
                let at = |p: usize, o: i32| ((p as i32 + o) << 1) + 5;
                let d = at(x, x0) * cos + at(y, y0) * sin;
                let m = if d.abs() < 32 {
                    mixed
                } else {
                    parts[((d <= 0) != turned) as usize]
                };
                let cell = self.side.cell(u.x + x, u.y + y);
                self.pic.motion[cell] = m
            }
        }
        self.plan = Plan::Wedge { parts, line }
    }
    /// Finish a unit with one motion.
    pub(super) fn whole(&mut self, u: &Cu, motion: Motion, refine: bool, flow: bool) {
        let p = self.s.parallel;
        if (u.x + u.w) >> p > u.x >> p && (u.y + u.h) >> p > u.y >> p {
            remember(&mut self.state.recent, motion, Motion::same)
        }
        self.store(u.area(), motion);
        self.plan = Plan::Whole {
            motion,
            refine,
            flow,
        }
    }
    /// Merging candidates up to an index, H.266 8.5.2.2.
    fn candidates(&self, u: &Cu, last: usize) -> [Motion; 6] {
        let mut picks = Candidates {
            list: [Motion::INTRA; 6],
            n: 0,
            last,
        };
        let _ = self.fill_candidates(u, &mut picks);
        picks.list
    }
    fn fill_candidates(&self, u: &Cu, picks: &mut Candidates) -> Option<()> {
        let (a1, b1) = self.spatial_candidates(u, picks)?;
        let most = self.s.merge;
        let lists = 2 - self.sh.kind.min(1);
        if picks.n < most
            && let Some(m) = self.temporal_candidate(u, lists)
        {
            picks.add(m)?;
        }
        for (i, m) in self.state.recent.iter().rev().enumerate() {
            if picks.n + 1 >= most {
                break;
            }
            if i > 1 || !same(m, &a1) && !same(m, &b1) {
                picks.add(*m)?;
            }
        }
        if picks.n > 1 && picks.n < most {
            let m = average_motion(picks.list[0], picks.list[1]);
            picks.add(m)?;
        }

        picks.pad(&self.refs.list[..lists]);
        Some(())
    }
    fn spatial_candidates(
        &self,
        u: &Cu,
        picks: &mut Candidates,
    ) -> Option<(Option<Motion>, Option<Motion>)> {
        let (x, y) = (u.x as isize, u.y as isize);
        let (w, h) = (u.w as isize, u.h as isize);
        let at = |x, y| self.mergeable(u, x, y);
        let b1 = at(x + w - 1, y - 1);
        if let Some(m) = b1 {
            picks.add(m)?;
        }
        let a1 = at(x - 1, y + h - 1);

        picks.distinct(a1, &b1)?;
        picks.distinct(at(x + w, y - 1), &b1)?;
        picks.distinct(at(x - 1, y + h), &a1)?;
        if picks.n < 4
            && let Some(m) = at(x - 1, y - 1)
            && !same(&m, &a1)
            && !same(&m, &b1)
        {
            picks.add(m)?;
        }
        Some((a1, b1))
    }
    fn temporal_candidate(&self, u: &Cu, lists: usize) -> Option<Motion> {
        let mut m = Motion::INTRA;
        for l in 0..lists {
            if let Some(v) = self.temporal(u, l, 0) {
                m.v[l] = v;
                m.refs[l] = 0
            }
        }
        (m.refs != [-1; 2]).then_some(m)
    }
    fn merge_difference(&mut self, u: &Cu) -> Motion {
        let s = self.s;
        let (w, h) = (u.w, u.h);
        let base = (s.merge > 1 && self.c.bin(MMVD_BASE)) as usize;
        let distance = self.c.index(7, MMVD_DISTANCE);
        let direction = self.c.raw(2);
        let step = 4 << distance << if self.h.mmvd_whole { 2 } else { 0 };
        let v = match direction {
            0 => Vector { x: step, y: 0 },
            1 => Vector { x: -step, y: 0 },
            2 => Vector { x: 0, y: step },
            _ => Vector { x: 0, y: -step },
        };
        let mut m = self.candidates(u, base)[base];
        self.moved(&mut m, v);
        m.restrict(w, h);
        m
    }
}
struct Candidates {
    list: [Motion; 6],
    n: usize,
    last: usize,
}
impl Candidates {
    fn distinct(&mut self, candidate: Option<Motion>, other: &Option<Motion>) -> Option<()> {
        if let Some(m) = candidate
            && !same(&m, other)
        {
            self.add(m)?;
        }
        Some(())
    }
    /// Stop reading motion as soon as the selected candidate is available.
    fn add(&mut self, m: Motion) -> Option<()> {
        self.list[self.n] = m;
        self.n += 1;
        (self.n <= self.last).then_some(())
    }
    fn pad(&mut self, refs: &[Vec<Target>]) {
        let count = refs.iter().map(Vec::len).min();
        let mut i = 0;
        while self.n <= self.last.min(5) {
            let r = if i < count.unwrap_or(0) { i as i8 } else { 0 };
            let mut m = Motion::INTRA;
            m.refs[..refs.len()].fill(r);
            i += 1;
            self.list[self.n] = m;
            self.n += 1;
        }
    }
}
fn same(m: &Motion, o: &Option<Motion>) -> bool {
    o.as_ref().is_some_and(|o| o.same(m))
}
fn mixed_motion(parts: [Motion; 2]) -> Motion {
    let mut mixed = parts[1];
    if parts[0].refs[0] >= 0 && parts[1].refs[1] >= 0
        || parts[0].refs[1] >= 0 && parts[1].refs[0] >= 0
    {
        for l in 0..2 {
            if parts[0].refs[l] >= 0 {
                mixed.v[l] = parts[0].v[l];
                mixed.refs[l] = parts[0].refs[l]
            }
        }
    }
    mixed
}
fn average_motion(mut m: Motion, o: Motion) -> Motion {
    for l in 0..2 {
        if m.refs[l] < 0 {
            m.v[l] = o.v[l];
            m.refs[l] = o.refs[l]
        } else if o.refs[l] >= 0 {
            m.v[l] = (m.v[l] + o.v[l]).round(1)
        }
    }
    m.half &= o.half;
    m.weight = 0;
    m
}

#[test]
fn spatial_candidates_stop_after_the_requested_distinct_motion() {
    let mut picks = Candidates {
        list: [Motion::INTRA; 6],
        n: 0,
        last: 1,
    };
    let mut first = Motion::INTRA;
    first.refs[0] = 0;
    let mut second = first;
    second.refs[0] = 1;
    picks.add(first).unwrap();
    picks.distinct(Some(first), &Some(first)).unwrap();
    assert_eq!(picks.n, 1);
    assert!(picks.distinct(Some(second), &Some(first)).is_none());
    assert_eq!(picks.list[1].refs, [1, -1]);
}
