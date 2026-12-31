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
mod merge;
mod sent;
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
            if !sent {
                continue;
            }
            if n == i {
                return (angle, distance);
            }
            n += 1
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
        let list = self.copy_neighbors(u, most, large);
        let mut v = if index < most { list[index] } else { list[0] };
        if !merge {
            v = (v.snap(shift) + delta.map(|v| v << shift)).wrap()
        }
        if large {
            remember(&mut self.state.copies, v, |a, b| a == b)
        }
        let m = Motion {
            v: [v, Vector::ZERO],
            ..Motion::INTRA
        };
        self.store(u.area(), m);
        self.plan = Plan::Copy(v)
    }
    fn copy_neighbors(&self, u: &Cu, most: usize, large: bool) -> [Vector; 8] {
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
        for (i, &v) in self.state.copies.iter().rev().enumerate() {
            if count >= most {
                break;
            }
            if i > 0 || !list[..near].contains(&v) {
                list[count] = v;
                count += 1
            }
        }
        list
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
    fn predicted(&self, u: &Cu, (l, index): (usize, usize), shift: u32, choice: usize) -> Vector {
        let poc = self.refs.list[l][index].poc;
        let (mut list, mut n) = self.predicted_neighbors(u, l, poc, shift);
        if n > choice {
            return list[choice];
        }
        if n < 2
            && let Some(v) = self.temporal(u, l, index)
        {
            list[n] = v.snap(shift);
            n += 1
        }
        for m in self.state.recent.iter().take(4) {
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
    fn predicted_neighbors(&self, u: &Cu, l: usize, poc: i32, shift: u32) -> ([Vector; 2], usize) {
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
        (list, n)
    }
    /// Motion of the same place in an earlier picture, H.266 8.5.2.11.
    pub fn temporal(&self, u: &Cu, l: usize, index: usize) -> Option<Vector> {
        if !self.h.temporal || u.w * u.h <= 32 {
            return None;
        }
        self.below_right(u, l, index)
            .or_else(|| self.collocated((u.x + u.w / 2, u.y + u.h / 2), l, index, false))
    }
    pub fn below_right(&self, u: &Cu, l: usize, index: usize) -> Option<Vector> {
        let (x, y) = (u.x + u.w, u.y + u.h);
        let [_, _, right, bottom] = self.area;
        if u.y >> self.s.ctb != y >> self.s.ctb || x >= right || y >= bottom {
            return None;
        }
        self.collocated((x, y), l, index, false)
    }
    /// Motion at a place of the collocated picture, scaled for a reference
    /// of this picture, H.266 8.5.2.12.
    pub fn collocated(
        &self,
        (x, y): (usize, usize),
        l: usize,
        index: usize,
        subblock: bool,
    ) -> Option<Vector> {
        let c = self.refs.collocated.as_deref()?;
        let (x, y) = (x & !7, y & !7);
        let m = &c.motion[c.cell(x, y)];
        let k = self.motion_list(m, l, subblock)?;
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
    fn motion_list(&self, m: &Motion, l: usize, subblock: bool) -> Option<usize> {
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
        Some(k)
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
