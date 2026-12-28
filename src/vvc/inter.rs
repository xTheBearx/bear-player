// Motion of inter units and of units that copy from their own picture,
// H.266 7.3.11.7, 8.5.2, 8.5.4 and 8.6.2.
use super::{context::*, unit::*, *};
/// How the current unit is predicted.
#[derive(Clone, Copy, Debug)]
pub enum Plan {
    /// One motion for everything, which may be refined by comparing the two
    /// predictions, and whether samples may follow the optical flow.
    Whole {
        motion: Motion,
        refine: bool,
        flow: bool,
    },
    Copy(Vector),
    /// The picture has the motion of every 8x8 block.
    Blocks,
    /// Motion from vectors at the corners.
    Affine {
        points: Points,
        motion: Motion,
    },
    /// Two parts along a line at an angle and a distance.
    Wedge {
        parts: [Motion; 2],
        line: (usize, usize),
    },
}
pub type Points = [[Vector; 3]; 2];
/// Vectors sent for a prediction list.
#[derive(Clone, Copy, Default)]
struct Sent {
    /// Reference picture, if the list is used.
    index: Option<usize>,
    delta: [Vector; 3],
    second: bool,
}
/// Angle and distance of a partition by its index.
fn partition(i: usize) -> (usize, usize) {
    let mut n = 0;
    // Lines through the middle appear once and only for some angles.
    for angle in 0..32 {
        for distance in 0..4 {
            let sent = match angle {
                0 | 8 | 16 | 24 => distance % 2 == 1,
                2..=5 | 11..=14 => true,
                18..=21 | 27..=30 => distance > 0,
                _ => false,
            };
            if sent {
                if n == i {
                    return (angle, distance);
                }
                n += 1
            }
        }
    }
    (0, 1)
}
/// Cosines of the partition angles in eighths.
pub const COSINES: [i32; 32] = [
    8, 0, 8, 8, 4, 4, 2, 0, 0, 0, -2, -4, -4, -8, -8, 0, -8, 0, -8, -8, -4, -4, -2, 0, 0, 0, 2, 4,
    4, 8, 8, 0,
];
/// Middle of a partition line relative to that of the block.
pub fn shift((angle, distance): (usize, usize), w: i32, h: i32) -> (i32, i32) {
    let along = |n: i32| {
        let v = (distance as i32 * n) >> 3;
        if angle < 16 { v } else { -v }
    };
    let across = !(angle % 16 == 8 || angle % 16 != 0 && h >= w);
    if across {
        (along(w) - w / 2, -h / 2)
    } else {
        (-w / 2, along(h) - h / 2)
    }
}
impl Worker<'_> {
    /// Motion of the unit, and whether it was merged.
    pub fn inter_unit(&mut self, u: &mut Cu, skip: bool) -> Option<bool> {
        let merge = skip || self.c.bin(MERGE);
        if u.unit.mode == COPY {
            self.copy_unit(u, merge)
        } else if self.refs.list[0].is_empty() || self.sh.kind == B && self.refs.list[1].is_empty()
        {
            return None;
        } else if merge {
            self.merge_unit(u, skip)
        } else {
            self.sent_unit(u)?
        }
        Some(merge)
    }
    fn copy_unit(&mut self, u: &Cu, merge: bool) {
        let most = self.s.ibc_merge;
        let large = u.w * u.h > 16;
        let (mut index, mut delta, mut shift) = (0, Vector::ZERO, 0);
        if merge {
            index = self.c.index(most - 1, MERGE_INDEX)
        } else {
            delta = self.difference();
            index += (most > 1 && self.c.bin(MVP)) as usize;
            shift = 4;
            if self.s.amvr && delta != Vector::ZERO && self.c.bin(AMVR_PRECISION + 1) {
                shift = 6
            }
        }
        // Neighbours on the left and above come first, then earlier vectors.
        let mut list = [Vector::ZERO; 8];
        let mut count = 0;
        let (x, y) = (u.x as isize, u.y as isize);
        if large {
            let a = self.motion(x - 1, y + u.h as isize - 1, COPY);
            let b = self.motion(x + u.w as isize - 1, y - 1, COPY);
            for m in a.iter().chain(b.iter()) {
                if count == 0 || list[0] != m.v[0] {
                    list[count] = m.v[0];
                    count += 1
                }
            }
        }
        let near = count;
        for (i, &v) in self.copies.iter().rev().enumerate() {
            if count >= most {
                break;
            }
            if i > 0 || !list[..near].contains(&v) {
                list[count] = v;
                count += 1
            }
        }
        let mut v = if index < most { list[index] } else { list[0] };
        if !merge {
            v = (v.snap(shift) + delta.map(|v| v << shift)).wrap()
        }
        if large {
            remember(&mut self.copies, v, |a, b| a == b)
        }
        let m = Motion {
            v: [v, Vector::ZERO],
            ..Motion::INTRA
        };
        self.store(u.area(), m);
        self.plan = Plan::Copy(v)
    }
    pub fn store(&mut self, area: [usize; 4], m: Motion) {
        Side::fill(&mut self.pic.motion, self.side.cols, area, m)
    }
    /// Motion at a decoded place that is predicted in the same way.
    pub fn motion(&self, x: isize, y: isize, mode: u8) -> Option<Motion> {
        if !self.open(x, y, 0) {
            return None;
        }
        let cell = self.side.cell(x as usize, y as usize);
        (self.side.unit(0, cell).mode == mode).then(|| self.pic.motion[cell])
    }
    /// Motion that a merged unit may take over. Units decoded in parallel
    /// with it do not count.
    pub fn mergeable(&self, u: &Cu, x: isize, y: isize) -> Option<Motion> {
        let p = self.s.parallel;
        if u.x as isize >> p == x >> p && u.y as isize >> p == y >> p {
            return None;
        }
        self.motion(x, y, INTER)
    }
    fn difference(&mut self) -> Vector {
        let mut size = [0; 2];
        for v in &mut size {
            *v = self.c.bin(MVD_ZERO) as i32
        }
        for v in &mut size {
            *v += (*v > 0 && self.c.bin(MVD_ONE)) as i32
        }
        for v in &mut size {
            if *v > 1 {
                *v += self.c.limited(1, 15, 17) as i32
            }
            if *v > 0 && self.c.bypass() {
                *v = -*v
            }
        }
        Vector {
            x: size[0],
            y: size[1],
        }
        .wrap()
    }
    fn merge_unit(&mut self, u: &mut Cu, skip: bool) {
        let (w, h) = (u.w, u.h);
        let s = self.s;
        let subblocks = match s.affine {
            true => s.subblock_merge,
            false => (s.sbtmvp && self.h.temporal) as usize,
        };
        if subblocks > 0 && w >= 8 && h >= 8 && self.c.bin(SUBBLOCK + self.varied(u)) {
            let index = self.c.index(subblocks - 1, SUBBLOCK_INDEX);
            return self.merge_subblocks(u, index, subblocks);
        }
        let small = w < 128 && h < 128;
        let combine = s.ciip && !skip && small && w * h >= 64;
        let wedge =
            s.gpm && small && self.sh.kind == B && w >= 8 && h >= 8 && w < 8 * h && h < 8 * w;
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
        if s.mmvd && self.c.bin(MMVD) {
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
    fn varied(&self, u: &Cu) -> usize {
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
        let (x0, y0) = shift(line, u.w as i32, u.h as i32);
        let (cos, sin) = (COSINES[line.0], COSINES[(line.0 + 8) % 32]);
        let turned = (13..=27).contains(&line.0);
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
    fn whole(&mut self, u: &Cu, motion: Motion, refine: bool, flow: bool) {
        let p = self.s.parallel;
        if (u.x + u.w) >> p > u.x >> p && (u.y + u.h) >> p > u.y >> p {
            remember(&mut self.recent, motion, Motion::same)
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
        let mut list = [Motion::INTRA; 6];
        let mut n = 0;
        let most = self.s.merge;
        let (x, y) = (u.x as isize, u.y as isize);
        let (w, h) = (u.w as isize, u.h as isize);
        macro_rules! add {
            ($m:expr) => {
                list[n] = $m;
                n += 1;
                if n > last {
                    return list;
                }
            };
        }
        let at = |x, y| self.mergeable(u, x, y);
        let same = |m: &Motion, o: &Option<Motion>| o.as_ref().is_some_and(|o| o.same(m));
        let b1 = at(x + w - 1, y - 1);
        if let Some(m) = b1 {
            add!(m);
        }
        let a1 = at(x - 1, y + h - 1);
        if let Some(m) = a1
            && !same(&m, &b1)
        {
            add!(m);
        }
        if let Some(m) = at(x + w, y - 1)
            && !same(&m, &b1)
        {
            add!(m);
        }
        if let Some(m) = at(x - 1, y + h)
            && !same(&m, &a1)
        {
            add!(m);
        }
        if n < 4
            && let Some(m) = at(x - 1, y - 1)
            && !same(&m, &a1)
            && !same(&m, &b1)
        {
            add!(m);
        }
        let lists = 2 - self.sh.kind.min(1);
        if n < most {
            let mut m = Motion::INTRA;
            for l in 0..lists {
                if let Some(v) = self.temporal(u, l, 0) {
                    m.v[l] = v;
                    m.refs[l] = 0
                }
            }
            if m.refs != [-1; 2] {
                add!(m);
            }
        }
        for (i, m) in self.recent.iter().rev().enumerate() {
            if n + 1 >= most {
                break;
            }
            if i > 1 || !same(m, &a1) && !same(m, &b1) {
                add!(*m);
            }
        }
        if n > 1 && n < most {
            let mut m = list[0];
            let o = list[1];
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
            add!(m);
        }
        let count = self.refs.list[..lists].iter().map(Vec::len).min();
        let mut i = 0;
        while n <= last.min(5) {
            let r = if i < count.unwrap_or(0) { i as i8 } else { 0 };
            let mut m = Motion::INTRA;
            m.refs[..lists].fill(r);
            i += 1;
            add!(m);
        }
        list
    }
    /// Motion with explicit pictures and differences of the vectors.
    fn sent_unit(&mut self, u: &mut Cu) -> Option<()> {
        let (w, h) = (u.w, u.h);
        let s = self.s;
        let mut uses = [true, false];
        if self.sh.kind == B {
            let context = 7 - ((1 + u.unit.w as usize + u.unit.h as usize) >> 1);
            if w + h != 12 && self.c.bin(DIRECTION + context) {
                uses[1] = true
            } else if self.c.bin(DIRECTION + 5) {
                uses = [false, true]
            }
        }
        let both = uses == [true; 2];
        let mut points = 1;
        if s.affine && w >= 16 && h >= 16 && self.c.bin(AFFINE + self.varied(u)) {
            points = 2 + (s.affine6 && self.c.bin(AFFINE_SIX)) as usize
        }
        let pair = self
            .refs
            .pair
            .filter(|_| s.smvd && !self.h.no_second_mvd && both && points == 1)
            .filter(|_| self.c.bin(SMVD));
        let mut sent = [Sent::default(); 2];
        for l in 0..2 {
            if !uses[l] {
                continue;
            }
            let count = self.refs.list[l].len();
            let index = match pair {
                Some(p) => p[l] as usize,
                None => {
                    let mut n = 0;
                    while n + 1 < count
                        && if n < 2 {
                            self.c.bin(REFERENCE + n)
                        } else {
                            self.c.bypass()
                        }
                    {
                        n += 1
                    }
                    n
                }
            };
            let mut delta = [Vector::ZERO; 3];
            if l == 1 && pair.is_some() {
                delta[0] = sent[0].delta[0].map(|v| -v)
            } else if l == 0 || !both || !self.h.no_second_mvd {
                for v in &mut delta[..points] {
                    *v = self.difference()
                }
            }
            sent[l] = Sent {
                index: Some(index),
                delta,
                second: self.c.bin(MVP),
            }
        }
        let moves = sent.iter().flat_map(|s| s.delta).any(|v| v != Vector::ZERO);
        let affine = points > 1;
        let mut precise = 2;
        if moves
            && if affine { s.affine_amvr } else { s.amvr }
            && self.c.bin(AMVR + affine as usize)
        {
            precise = if affine {
                [0, 4][self.c.bin(AMVR_PRECISION + 2) as usize]
            } else if !self.c.bin(AMVR_PRECISION) {
                3
            } else {
                4 + 2 * self.c.bin(AMVR_PRECISION + 1) as u32
            }
        }
        let mut m = Motion::INTRA;
        m.half = precise == 3;
        for (r, s) in m.refs.iter_mut().zip(&sent) {
            *r = s.index.map_or(-1, |i| i as i8)
        }
        if s.bcw && both && w * h >= 256 && !self.weighted(&m) {
            let most = if self.refs.past { 4 } else { 2 };
            m.weight = self.c.index(most, BCW) as u8
        }
        if affine {
            self.sent_affine(u, m, points, sent.map(|s| (s.delta, s.second)), precise);
            return Some(());
        }
        for (l, s) in sent.iter().enumerate() {
            if let Some(i) = s.index {
                let v = self.predicted(u, l, i, precise, s.second as usize);
                m.v[l] = (v + s.delta[0].map(|v| v << precise)).wrap()
            }
        }
        self.whole(u, m, false, pair.is_none());
        Some(())
    }
    /// Whether explicit weights replace the plain average of a motion.
    pub fn weighted(&self, m: &Motion) -> bool {
        let Some(w) = &self.sh.weights else {
            return false;
        };
        (0..2).any(|l| {
            usize::try_from(m.refs[l])
                .ok()
                .and_then(|i| w.list[l].get(i))
                .is_some_and(|w| w.luma || w.chroma)
        })
    }
    /// The vector of a neighbour that points into the same picture.
    pub fn towards(&self, m: &Motion, l: usize, poc: i32) -> Option<Vector> {
        [l, 1 - l].into_iter().find_map(|k| {
            let i = usize::try_from(m.refs[k]).ok()?;
            (self.refs.list[k].get(i)?.poc == poc).then(|| m.v[k])
        })
    }
    /// Prediction of a sent vector, H.266 8.5.2.8.
    fn predicted(&self, u: &Cu, l: usize, index: usize, shift: u32, choice: usize) -> Vector {
        let poc = self.refs.list[l][index].poc;
        let (x, y) = (u.x as isize, u.y as isize);
        let (w, h) = (u.w as isize, u.h as isize);
        let first = |places: &[(isize, isize)]| {
            places
                .iter()
                .find_map(|&(x, y)| self.towards(&self.motion(x, y, INTER)?, l, poc))
                .map(|v| v.snap(shift))
        };
        let a = first(&[(x - 1, y + h), (x - 1, y + h - 1)]);
        let b = first(&[(x + w, y - 1), (x + w - 1, y - 1), (x - 1, y - 1)]);
        let mut list = [Vector::ZERO; 2];
        let mut n = 0;
        for v in a.into_iter().chain(b) {
            if n == 0 || list[0] != v {
                list[n] = v;
                n += 1
            }
        }
        if n > choice {
            return list[choice];
        }
        if n < 2
            && let Some(v) = self.temporal(u, l, index)
        {
            list[n] = v.snap(shift);
            n += 1
        }
        for m in self.recent.iter().take(4) {
            for k in [l, 1 - l] {
                let i = m.refs[k];
                if n < 2 && i >= 0 && self.refs.list[k][i as usize].poc == poc {
                    list[n] = m.v[k].snap(shift);
                    n += 1
                }
            }
        }
        list[choice]
    }
    /// Motion of the same place in an earlier picture, H.266 8.5.2.11.
    pub fn temporal(&self, u: &Cu, l: usize, index: usize) -> Option<Vector> {
        if !self.h.temporal || u.w * u.h <= 32 {
            return None;
        }
        self.below_right(u, l, index)
            .or_else(|| self.collocated(u.x + u.w / 2, u.y + u.h / 2, l, index, false))
    }
    pub fn below_right(&self, u: &Cu, l: usize, index: usize) -> Option<Vector> {
        let (x, y) = (u.x + u.w, u.y + u.h);
        let [_, _, right, bottom] = self.area;
        if u.y >> self.s.ctb != y >> self.s.ctb || x >= right || y >= bottom {
            return None;
        }
        self.collocated(x, y, l, index, false)
    }
    /// Motion at a place of the collocated picture, scaled for a reference
    /// of this picture, H.266 8.5.2.12.
    pub fn collocated(
        &self,
        x: usize,
        y: usize,
        l: usize,
        index: usize,
        subblock: bool,
    ) -> Option<Vector> {
        let c = self.refs.collocated.as_deref()?;
        let (x, y) = (x & !7, y & !7);
        let m = &c.motion[c.cell(x, y)];
        let k = match (m.refs[0] >= 0, m.refs[1] >= 0) {
            (false, false) => return None,
            (true, true) if subblock || self.refs.past => l,
            (true, true) => self.sh.collocated.0 as usize,
            (first, _) => {
                let k = !first as usize;
                if subblock && k != l && !self.refs.past {
                    return None;
                }
                k
            }
        };
        let block = (y >> c.ctb) * c.ctbs + (x >> c.ctb);
        let slice = c.slices.get(c.slice[block] as usize)?;
        let (poc, long) = slice.refs[k][m.refs[k] as usize];
        let t = self.refs.list[l].get(index)?;
        if long != t.long {
            return None;
        }
        let v = m.v[k].compress();
        let (from, to) = (c.poc - poc, self.pic.poc - t.poc);
        Some(if long || from == to {
            v.clip()
        } else {
            v.stretch(to, from)
        })
    }
}
/// Move an entry to the end of a short history.
fn remember<T: Copy>(list: &mut Vec<T>, v: T, same: impl Fn(&T, &T) -> bool) {
    if let Some(i) = list.iter().position(|o| same(o, &v)) {
        list.remove(i);
    } else if list.len() == 5 {
        list.remove(0);
    }
    list.push(v)
}
#[test]
fn partitions() {
    let list: Vec<_> = (0..64).map(partition).collect();
    assert_eq!(list[..3], [(0, 1), (0, 3), (2, 0)]);
    assert_eq!(list[17..21], [(5, 3), (8, 1), (8, 3), (11, 0)]);
    assert_eq!(list[35..39], [(14, 3), (16, 1), (16, 3), (18, 1)]);
    assert_eq!(list[63], (30, 3));
}
