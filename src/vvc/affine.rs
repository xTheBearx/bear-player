// Units with motion that varies inside them, H.266 8.5.5.
use super::{inter::*, unit::*, *};
/// A motion model that a unit may take over.
#[derive(Clone, Copy)]
struct Model {
    points: Points,
    six: bool,
    /// Pictures and weights.
    motion: Motion,
}
/// Change of a vector across and down, in 1/128 of its units per sample.
#[derive(Clone, Copy, Debug)]
pub struct Slope {
    start: Vector,
    across: Vector,
    down: Vector,
}
impl Slope {
    fn new(p: &[Vector; 3], six: bool, w: usize, h: usize) -> Self {
        let scale = |a: Vector, b: Vector, n: usize| (a - b).map(|v| v << (7 - n.ilog2()));
        let across = scale(p[1], p[0], w);
        Self {
            start: p[0].map(|v| v << 7),
            across,
            down: if six {
                scale(p[2], p[0], h)
            } else {
                Vector {
                    x: -across.y,
                    y: across.x,
                }
            },
        }
    }
    fn at(&self, x: i32, y: i32) -> Vector {
        let f = |s: i32, a: i32, d: i32| s as i64 + a as i64 * x as i64 + d as i64 * y as i64;
        // Damaged streams may leave the range of the format.
        let cut = |v: i64| v.clamp(-1 << 30, 1 << 30) as i32;
        Vector {
            x: cut(f(self.start.x, self.across.x, self.down.x)),
            y: cut(f(self.start.y, self.across.y, self.down.y)),
        }
        .round(7)
        .clip()
    }
    /// Whether the samples for a block lie too far apart to be read together.
    fn wild(&self, both: bool) -> bool {
        let (a, d) = (self.across, self.down);
        let (ax, dy) = (4 * (2048 + a.x), 4 * (2048 + d.y));
        let (ay, dx) = (4 * a.y, 4 * d.x);
        let size = |v: &[i32]| {
            let most = v.iter().copied().fold(0, i32::max);
            let least = v.iter().copied().fold(0, i32::min);
            (((most - least) >> 11) + 9) as i64
        };
        if both {
            size(&[ax, dx, ax + dx]) * size(&[ay, dy, ay + dy]) > 225
        } else {
            size(&[ax]) * size(&[ay]) > 165 || size(&[dx]) * size(&[dy]) > 165
        }
    }
    /// How the vectors of 16 samples differ from the one of their block.
    fn deltas(&self) -> [[Vector; 4]; 4] {
        let (a, d) = (self.across, self.down);
        std::array::from_fn(|y| {
            std::array::from_fn(|x| {
                let f = |a: i32, d: i32| (x as i32 * 4 - 6) * a + (y as i32 * 4 - 6) * d;
                Vector {
                    x: f(a.x, d.x),
                    y: f(a.y, d.y),
                }
                .round(8)
                .map(|v| v.clamp(-31, 31))
            })
        })
    }
}
fn field_at(field: &mut Motion, slopes: &[(Slope, bool); 2], u: &Cu, (x, y): (usize, usize)) {
    for (l, (s, wild)) in slopes.iter().enumerate() {
        if field.refs[l] >= 0 {
            let (x, y) = if *wild {
                (u.w / 2, u.h / 2)
            } else {
                (x + 2, y + 2)
            };
            field.v[l] = s.at(x as i32, y as i32)
        }
    }
}
impl Worker<'_> {
    /// Store the motion of every block of a unit with an affine model.
    fn spread(&mut self, u: &mut Cu, m: Model) {
        u.unit.flags |= Unit::SUBBLOCKS | Unit::AFFINE | if m.six { Unit::SIX } else { 0 };
        let mut field = m.motion;
        let slopes = m
            .points
            .map(|p| Slope::new(&p, m.six, u.w, u.h))
            .map(|s| (s, s.wild(m.motion.both())));
        for y in (0..u.h).step_by(4) {
            let row = self.side.cell(u.x, u.y + y);
            for x in (0..u.w).step_by(4) {
                field_at(&mut field, &slopes, u, (x, y));
                self.pic.motion[row + x / 4] = field
            }
        }
        let place = self.side.block(u.x, u.y);
        self.side.control[place] = m.points;
        self.plan = Plan::Affine {
            points: m.points,
            motion: m.motion,
        }
    }
    /// Vector differences inside the blocks of an affine unit, where samples
    /// are refined by them.
    pub fn refinement(&self, u: &Cu, p: &Points, m: &Motion, l: usize) -> Option<[[Vector; 4]; 4]> {
        let six = u.unit.is(Unit::SIX);
        let p = &p[l];
        let same = p[1] == p[0] && (!six || p[2] == p[0]);
        let i = usize::try_from(m.refs[l]).ok()?;
        if !self.h.prof || same || self.refs.list[l][i].other {
            return None;
        }
        let s = Slope::new(p, six, u.w, u.h);
        (!s.wild(m.both())).then(|| s.deltas())
    }
    /// Continue the model of a neighbour to the corners of this unit.
    fn inherit(&self, u: &Cu, n: &Unit, l: usize) -> [Vector; 3] {
        let (nx, ny) = (n.x as usize, n.y as usize);
        let (nw, nh) = (1usize << n.w, 1usize << n.h);
        let bottom = ny + nh;
        // Only the last row of the tree blocks above is at hand.
        let above = bottom == u.y && bottom.trailing_zeros() as usize >= self.s.ctb;
        let (s, top) = if above {
            let at = |x: usize| self.pic.motion[self.side.cell(x, bottom - 1)].v[l];
            let p = [at(nx), at(nx + nw - 1), Vector::ZERO];
            (Slope::new(&p, false, nw, nh), u.y)
        } else {
            let p = &self.side.control[self.side.block(nx, ny)][l];
            (Slope::new(p, n.is(Unit::SIX), nw, nh), ny)
        };
        let (x, y) = (u.x as i32 - nx as i32, u.y as i32 - top as i32);
        [s.at(x, y), s.at(x + u.w as i32, y), s.at(x, y + u.h as i32)]
    }
    pub fn merge_subblocks(&mut self, u: &mut Cu, index: usize, most: usize) {
        let mut n = 0;
        if self.s.sbtmvp && self.take_earlier(u, index == 0) {
            if index == 0 {
                return;
            }
            n = 1
        }
        let m = self.model(u, index - n, most - n);
        self.spread(u, m)
    }
    /// Find the model with a number, without that of an earlier picture.
    fn model(&self, u: &Cu, index: usize, most: usize) -> Model {
        if self.s.affine
            && let Some(m) = self.nearby_model(u, index, most)
        {
            return m;
        }
        let mut motion = Motion::INTRA;
        motion.refs[..2 - self.sh.kind.min(1)].fill(0);
        Model {
            points: Default::default(),
            six: false,
            motion,
        }
    }
    fn inherited_neighbor(&self, u: &Cu, x: isize, y: isize) -> Option<(Motion, Unit)> {
        let m = self.mergeable(u, x, y)?;
        let n = self.neighbour(x, y, 0)?;
        n.is(Unit::AFFINE).then_some((m, n))
    }
    fn nearby_model(&self, u: &Cu, index: usize, most: usize) -> Option<Model> {
        let mut n = 0;
        let [x, y, w, h] = u.area().map(|v| v as isize);
        let left = [(x - 1, y + h), (x - 1, y + h - 1)];
        let top = [(x + w, y - 1), (x + w - 1, y - 1), (x - 1, y - 1)];
        for side in [&left[..], &top] {
            let found = side
                .iter()
                .find_map(|&(x, y)| self.inherited_neighbor(u, x, y));
            if let Some((motion, v)) = found {
                if n == index {
                    return Some(self.inherited_model(u, motion, &v));
                }
                n += 1
            }
        }
        let corners = self.corners(u);
        for kind in if self.s.affine6 { 0 } else { 4 }..6 {
            if n >= most {
                break;
            }
            if let Some(m) = construct(&corners, kind, u.w, u.h) {
                if n == index {
                    return Some(m);
                }
                n += 1
            }
        }
        None
    }
    fn inherited_model(&self, u: &Cu, motion: Motion, v: &Unit) -> Model {
        let mut points = Points::default();
        for (l, p) in points.iter_mut().enumerate() {
            if motion.refs[l] >= 0 {
                *p = self.inherit(u, v, l)
            }
        }
        Model {
            points,
            six: v.is(Unit::SIX),
            motion,
        }
    }
    /// Motion near the four corners; that of the last is from an earlier
    /// picture.
    fn corners(&self, u: &Cu) -> [Option<Motion>; 4] {
        let (x, y) = (u.x as isize, u.y as isize);
        let (w, h) = (u.w as isize, u.h as isize);
        let first =
            |places: &[(isize, isize)]| places.iter().find_map(|&(x, y)| self.mergeable(u, x, y));
        let mut last = Motion::INTRA;
        if self.h.temporal {
            for l in 0..2 - self.sh.kind.min(1) {
                if let Some(v) = self.below_right(u, l, 0) {
                    last.v[l] = v;
                    last.refs[l] = 0
                }
            }
        }
        [
            first(&[(x - 1, y - 1), (x, y - 1), (x - 1, y)]),
            first(&[(x + w - 1, y - 1), (x + w, y - 1)]),
            first(&[(x - 1, y + h - 1), (x - 1, y + h)]),
            (last.refs != [-1; 2]).then_some(last),
        ]
    }
    /// Motion of an earlier picture for every block of 8x8 samples, H.266
    /// 8.5.5.3. Tells whether there is any, and stores it on demand.
    fn take_earlier(&mut self, u: &mut Cu, store: bool) -> bool {
        let Some(c) = self.refs.collocated.clone().filter(|_| self.h.temporal) else {
            return false;
        };

        let offset = self.earlier_offset(u, c.poc);
        let origin = (u.x, u.y);
        let find = |x, y| self.earlier_motion(origin, offset, (x, y));
        let Some(middle) = find(u.x + u.w / 2, u.y + u.h / 2) else {
            return false;
        };
        if store {
            u.unit.flags |= Unit::SUBBLOCKS;
            let mut field = [middle; 256];
            let cols = u.w / 8;
            for (i, m) in field[..cols * u.h / 8].iter_mut().enumerate() {
                let (x, y) = (i % cols * 8 + 4, i / cols * 8 + 4);
                *m = find(u.x + x, u.y + y).unwrap_or(middle)
            }
            self.store_earlier(u, &field, cols);
            self.plan = Plan::Blocks
        }
        true
    }
    fn earlier_offset(&self, u: &Cu, poc: i32) -> Vector {
        let (x, y) = (u.x as isize, u.y as isize);
        let mut offset = Vector::ZERO;
        if let Some(m) = self.mergeable(u, x - 1, y + u.h as isize - 1) {
            for l in 0..2 - self.sh.kind.min(1) {
                let i = m.refs[l];
                if i >= 0 && self.refs.list[l][i as usize].poc == poc {
                    offset = m.v[l].round(4);
                    break;
                }
            }
        }
        offset
    }
    fn earlier_motion(
        &self,
        (ux, uy): (usize, usize),
        offset: Vector,
        (x, y): (usize, usize),
    ) -> Option<Motion> {
        let size = 1 << self.s.ctb;
        let (cx, cy) = (ux & !(size - 1), uy & !(size - 1));
        let right = (self.area[2] - 1).min(cx + size + 3);
        let bottom = (self.p.h - 1).min(cy + size - 1);
        let x = (x as i32 + offset.x).clamp(cx as i32, right as i32) as usize;
        let y = (y as i32 + offset.y).clamp(cy as i32, bottom as i32) as usize;
        let mut m = Motion::INTRA;
        for l in 0..2 - self.sh.kind.min(1) {
            if let Some(v) = self.collocated((x, y), l, 0, true) {
                m.v[l] = v;
                m.refs[l] = 0
            }
        }
        (m.refs != [-1; 2]).then_some(m)
    }
    fn store_earlier(&mut self, u: &Cu, field: &[Motion], cols: usize) {
        for y in 0..u.h / 8 {
            for x in 0..cols {
                let m = field[y * cols + x];
                let (x, y) = (u.x + 8 * x, u.y + 8 * y);
                let cell = self.side.cell(x, y);
                let motion = &mut self.pic.motion;
                motion[cell..cell + 2].fill(m);
                motion[cell + self.side.cols..][..2].fill(m)
            }
        }
    }
}
impl Worker<'_> {
    /// Affine unit with differences sent for its corners.
    pub fn sent_affine(
        &mut self,
        u: &mut Cu,
        motion: Motion,
        (count, shift): (usize, u32),
        sent: [([Vector; 3], bool); 2],
    ) {
        let mut points = Points::default();
        for l in 0..2 {
            let Ok(i) = usize::try_from(motion.refs[l]) else {
                continue;
            };
            let (delta, second) = sent[l];
            let p = self.predicted_corners(u, (l, i), (count, shift), second as usize);
            for k in 0..count {
                let mut d = delta[k].map(|v| v << shift);
                if k > 0 {
                    d = d + delta[0].map(|v| v << shift)
                }
                points[l][k] = (p[k] + d).wrap()
            }
        }
        let model = Model {
            points,
            six: count == 3,
            motion,
        };
        self.spread(u, model)
    }
    fn inherited_corners(&self, u: &Cu, l: usize, poc: i32, shift: u32) -> (Points, usize) {
        let mut list = [[Vector::ZERO; 3]; 2];
        let mut n = 0;
        let (x, y) = (u.x as isize, u.y as isize);
        let (w, h) = (u.w as isize, u.h as isize);
        let left = [(x - 1, y + h), (x - 1, y + h - 1)];
        let top = [(x + w, y - 1), (x + w - 1, y - 1), (x - 1, y - 1)];
        for side in [&left[..], &top] {
            let found = side.iter().find_map(|&(x, y)| {
                let m = self.motion(x, y, INTER)?;
                let n = self.neighbour(x, y, 0).filter(|n| n.is(Unit::AFFINE))?;
                let k = [l, 1 - l].into_iter().find(|&k| {
                    usize::try_from(m.refs[k]).is_ok_and(|i| self.refs.list[k][i].poc == poc)
                })?;
                Some(self.inherit(u, &n, k))
            });
            if let Some(p) = found {
                list[n] = p.map(|v| v.snap(shift));
                n += 1
            }
        }
        (list, n)
    }
    fn neighbor_corners(&self, u: &Cu, l: usize, poc: i32, shift: u32) -> [Option<Vector>; 3] {
        let (x, y) = (u.x as isize, u.y as isize);
        let (w, h) = (u.w as isize, u.h as isize);
        let first = |places: &[(isize, isize)]| {
            places
                .iter()
                .find_map(|&(x, y)| self.towards(&self.motion(x, y, INTER)?, l, poc))
                .map(|v| v.snap(shift))
        };
        [
            first(&[(x - 1, y - 1), (x, y - 1), (x - 1, y)]),
            first(&[(x + w - 1, y - 1), (x + w, y - 1)]),
            first(&[(x - 1, y + h - 1), (x - 1, y + h)]),
        ]
    }
    /// Predictions of the vectors at the corners, H.266 8.5.5.7.
    fn predicted_corners(
        &self,
        u: &Cu,
        (l, index): (usize, usize),
        (count, shift): (usize, u32),
        choice: usize,
    ) -> [Vector; 3] {
        let poc = self.refs.list[l][index].poc;
        let (mut list, mut n) = self.inherited_corners(u, l, poc, shift);
        if n > choice {
            return list[choice];
        }
        let corners = self.neighbor_corners(u, l, poc, shift);
        if n < 2 && corners[..count].iter().all(Option::is_some) {
            list[n] = corners.map(Option::unwrap_or_default);
            n += 1
        }
        for v in corners.into_iter().rev().flatten() {
            if n < 2 {
                list[n] = [v; 3];
                n += 1
            }
        }
        if n < 2
            && let Some(v) = self.temporal(u, l, index)
        {
            list[n] = [v.snap(shift); 3]
        }
        list[choice]
    }
}
/// Build a model from the motion at three or two corners.
fn construct(corners: &[Option<Motion>; 4], kind: usize, w: usize, h: usize) -> Option<Model> {
    let (c, count) = used_corners(corners, kind)?;
    let mut points = Points::default();
    let mut motion = Motion::INTRA;
    for (l, p) in points.iter_mut().enumerate() {
        let r = c[0].refs[l];
        if r < 0 || c[..count].iter().any(|m| m.refs[l] != r) {
            continue;
        }
        motion.refs[l] = r;
        *p = control_points(c.map(|m| m.v[l]), kind, w, h);
    }
    if motion.refs == [-1; 2] {
        return None;
    }
    if motion.both() {
        motion.weight = c[0].weight
    }
    Some(Model {
        points,
        six: kind < 4,
        motion,
    })
}
fn used_corners(corners: &[Option<Motion>; 4], kind: usize) -> Option<([Motion; 3], usize)> {
    const USED: [&[usize]; 6] = [
        &[0, 1, 2],
        &[0, 1, 3],
        &[0, 2, 3],
        &[1, 2, 3],
        &[0, 1],
        &[0, 2],
    ];
    let used = USED[kind];
    let mut c = [Motion::INTRA; 3];
    for (m, &i) in c.iter_mut().zip(used) {
        *m = corners[i]?
    }
    Some((c, used.len()))
}
fn control_points([a, b, d]: [Vector; 3], kind: usize, w: usize, h: usize) -> [Vector; 3] {
    match kind {
        0 => [a, b, d],
        1 => [a, b, (d + a - b).clip()],
        2 => [a, (d + a - b).clip(), b],
        3 => [(a + b - d).clip(), a, b],
        4 => [a, b, Vector::ZERO],
        _ => {
            let shift = 7 + w.ilog2() - h.ilog2();
            let v = Vector {
                x: (a.x << 7) + ((b.y - a.y) << shift),
                y: (a.y << 7) - ((b.x - a.x) << shift),
            };
            [a, v.round(7).clip(), Vector::ZERO]
        }
    }
}
#[test]
fn slopes() {
    let p = [Vector { x: 16, y: 0 }, Vector { x: 32, y: 8 }, Vector::ZERO];
    let s = Slope::new(&p, false, 16, 16);
    assert_eq!(s.at(0, 0), p[0]);
    assert_eq!(s.at(16, 0), p[1]);
    // Four parameters turn and zoom, so that down follows from across.
    assert_eq!(s.at(0, 16), Vector { x: 8, y: 16 });
    assert!(!s.wild(false));
}

#[test]
fn affine_models_require_a_common_reference_for_every_used_corner() {
    let mut first = Motion::INTRA;
    first.refs = [1, 2];
    let mut second = first;
    second.refs[1] = 1;
    let corners = [Some(first), Some(second), None, None];
    assert!(construct(&corners, 0, 16, 16).is_none());
    let model = construct(&corners, 4, 16, 16).unwrap();
    assert_eq!(model.motion.refs, [1, -1]);
    assert!(!model.six);
}
