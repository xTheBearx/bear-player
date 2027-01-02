// Motion vector prediction and inter blocks, H.265 7.3.8.6 and 8.5.3.
use super::{context::*, predict, *};
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Vector {
    pub x: i16,
    pub y: i16,
}
/// Vector and reference index per list. A negative index means unused.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Motion {
    pub v: [Vector; 2],
    pub refs: [i8; 2],
}
impl Motion {
    pub const INTRA: Self = Self {
        v: [Vector { x: 0, y: 0 }; 2],
        refs: [-1; 2],
    };
    pub fn inter(self) -> bool {
        self.refs != [-1; 2]
    }
}
impl Vector {
    fn scale(self, from: i32, to: i32) -> Self {
        let td = from.clamp(-128, 127);
        let tb = to.clamp(-128, 127);
        if td == 0 {
            return self;
        }
        let tx = (16384 + td.abs() / 2) / td;
        let factor = ((tb * tx + 32) >> 6).clamp(-4096, 4095);
        let f = |v: i16| {
            let n = factor * v as i32;
            (n.signum() * ((n.abs() + 127) >> 8)).clamp(-32768, 32767) as i16
        };
        Self {
            x: f(self.x),
            y: f(self.y),
        }
    }
}
/// A prediction block inside its coding block.
#[derive(Clone, Copy)]
pub struct Part {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    /// Coding block position and size.
    pub cb: (usize, usize, usize),
    pub mode: usize,
    pub index: usize,
}
fn difference(r: &mut Cabac) -> [i32; 2] {
    let some = [r.bin(MVD), r.bin(MVD)];
    let more = some.map(|v| v);
    let mut big = [false; 2];
    for i in 0..2 {
        big[i] = more[i] && r.bin(MVD + 1)
    }
    std::array::from_fn(|i| {
        if !some[i] {
            return 0;
        }
        let mut v = 1i32;
        if big[i] {
            let mut k = 1;
            let mut base = 0i32;
            while k < 17 && r.bypass() {
                base += 1 << k;
                k += 1
            }
            v = 2 + base + r.raw(k) as i32
        }
        if r.bypass() { -v } else { v }
    })
}
mod candidates;

#[derive(Clone, Copy)]
struct Sampling {
    c: usize,
    sub: (usize, usize),
    depth: usize,
}
impl Plane<Arc<Rows<u16>>> {
    fn source(&self, depth: usize) -> predict::Source<'_> {
        predict::Source {
            data: &self.data,
            stride: self.stride,
            w: self.w,
            h: self.h,
            depth,
        }
    }
}
impl Slice {
    fn single_identity(&self, m: Motion, i: usize, c: usize) -> bool {
        if m.refs[1 - i] >= 0 {
            return false;
        }
        !self.weighted
            || self.weights[i]
                .get(m.refs[i] as usize)
                .is_some_and(|w| w[c] == (1 << self.denom[c.min(1)], 0))
    }
}
// Vectors are in units of a quarter luma sample.
fn split(at: usize, v: i32, sub: usize) -> (i32, i32) {
    let shift = 2 + sub.ilog2();
    let eighths = if sub == 1 { 2 * (v & 3) } else { v & 7 };
    ((at / sub) as i32 + (v >> shift), eighths)
}
impl Worker<'_> {
    /// Picture order count of a reference in the current slice.
    fn count(&self, list: usize, index: i8) -> i32 {
        self.table[list][index as usize & 15].0
    }

    fn scaled_prediction(
        &self,
        m: &Motion,
        list: usize,
        (poc, long): (i32, bool),
    ) -> Option<Vector> {
        [list, 1 - list]
            .into_iter()
            .find(|&l| m.refs[l] >= 0 && self.table[l][m.refs[l] as usize & 15].1 == long)
            .map(|l| {
                if long {
                    return m.v[l];
                }
                m.v[l].scale(
                    self.h.poc.wrapping_sub(self.count(l, m.refs[l])),
                    self.h.poc.wrapping_sub(poc),
                )
            })
    }
    fn direct_prediction(&self, m: &Motion, list: usize, poc: i32) -> Option<Vector> {
        [list, 1 - list]
            .into_iter()
            .find(|&l| m.refs[l] >= 0 && self.count(l, m.refs[l]) == poc)
            .map(|l| m.v[l])
    }
    fn spatial_prediction(&self, p: &Part, list: usize, index: usize) -> [Option<Vector>; 2] {
        let (poc, long) = self.table[list][index];
        let (x, y, w, h) = (p.x as isize, p.y as isize, p.w as isize, p.h as isize);

        let same = |m: &Motion| self.direct_prediction(m, list, poc);
        let scaled = |m: &Motion| self.scaled_prediction(m, list, (poc, long));
        let left = [
            self.neighbour(p, x - 1, y + h),
            self.neighbour(p, x - 1, y + h - 1),
        ];
        let above = [
            self.neighbour(p, x + w, y - 1),
            self.neighbour(p, x + w - 1, y - 1),
            self.neighbour(p, x - 1, y - 1),
        ];
        let has = left.iter().any(Option::is_some);
        let mut a = left.iter().flatten().find_map(same);
        if a.is_none() {
            a = left.iter().flatten().find_map(scaled)
        }
        let mut b = above.iter().flatten().find_map(same);
        if !has {
            if b.is_some() {
                a = b
            }
            b = above.iter().flatten().find_map(scaled)
        }
        [a, b.filter(|v| Some(*v) != a)]
    }
    fn predictor(&self, p: &Part, list: usize, index: usize, second: bool) -> Vector {
        let [a, b] = self.spatial_prediction(p, list, index);
        let mut list_of = [Vector::default(); 3];
        let mut n = 0;
        for v in [a, b].into_iter().flatten() {
            list_of[n] = v;
            n += 1
        }
        if n < 2
            && n <= second as usize
            && self.h.temporal
            && let Some(v) = self.temporal(p, list, index)
        {
            list_of[n] = v;
        }
        list_of[second as usize]
    }

    fn motion_lists(&mut self, p: &Part, depth: usize) -> [bool; 2] {
        let both = self.h.kind == 0;
        if !both {
            [true, false]
        } else if p.w + p.h != 12 && self.r.bin(IDC + depth) {
            [true; 2]
        } else if self.r.bin(IDC + 4) {
            [false, true]
        } else {
            [true, false]
        }
    }
    fn reference_index(&mut self, i: usize) -> usize {
        let last = self.h.count[i] - 1;
        let mut index = 0;
        while index < last
            && if index < 2 {
                self.r.bin(REF + index)
            } else {
                self.r.bypass()
            }
        {
            index += 1
        }
        index
    }
    fn explicit(&mut self, p: &Part, depth: usize) -> Option<Motion> {
        let lists = self.motion_lists(p, depth);
        let mut m = Motion::INTRA;
        for i in 0..2 {
            if !lists[i] {
                continue;
            }
            let index = self.reference_index(i);
            let d = if i == 1 && lists[0] && self.h.mvd_zero {
                [0; 2]
            } else {
                difference(&mut self.r)
            };
            let second = self.r.bin(MVP);
            let v = self.predictor(p, i, index, second);
            m.refs[i] = index as i8;
            m.v[i] = Vector {
                x: v.x.wrapping_add(d[0] as i16),
                y: v.y.wrapping_add(d[1] as i16),
            }
        }
        Some(m)
    }
    fn merge_index(&mut self) -> usize {
        let max = self.h.merge - 1;
        if max == 0 || !self.r.bin(MERGEI) {
            return 0;
        }
        let mut n = 1;
        while n < max && self.r.bypass() {
            n += 1
        }
        n
    }
    fn block(&mut self, p: &Part, skip: bool, depth: usize) -> Option<bool> {
        let merged = skip || self.r.bin(MERGE);
        let m = if merged {
            let index = self.merge_index();
            let mut m = self.merge(p, index);
            if m.refs[0] >= 0 && m.refs[1] >= 0 && p.w + p.h == 12 {
                m.refs[1] = -1;
                m.v[1] = Vector::default()
            }
            m
        } else {
            self.explicit(p, depth)?
        };
        let cols = self.pic.cols;
        for y in p.y / 4..(p.y + p.h) / 4 {
            self.pic.motion.from(y * cols + p.x / 4)[..p.w / 4].fill(m)
        }
        self.compensate(p, m)?;
        Some(merged)
    }
}
impl Worker<'_> {
    fn compensate(&mut self, p: &Part, m: Motion) -> Option<()> {
        let (dx, dy) = self.s.sub();
        for i in 0..2 {
            if m.refs[i] >= 0 {
                // Filters reach four lines below the block.
                let reference = self.refs[i].get(m.refs[i] as usize)?;
                let end = (p.y + p.h) as i32 + (m.v[i].y as i32 >> 2) + 5;
                let end = end.clamp(1, self.s.h as i32) as usize;
                reference.pic.lines.wait(end)
            }
        }
        for c in 0..self.pic.planes.len() {
            let (sx, sy) = if c == 0 { (1, 1) } else { (dx, dy) };
            let depth = self.s.depth[c.min(1)];
            if depth > 12 {
                return None;
            }
            let sampling = Sampling {
                c,
                sub: (sx, sy),
                depth,
            };
            self.predict_plane(p, m, sampling)?;
        }
        Some(())
    }
    fn predict_plane(&mut self, p: &Part, m: Motion, sampling: Sampling) -> Option<()> {
        let Sampling { c, sub, depth } = sampling;
        let (sx, sy) = sub;
        let (w, h) = (p.w / sx, p.h / sy);
        for i in 0..2 {
            if m.refs[i] < 0 {
                continue;
            }
            let reference = self.refs[i].get(m.refs[i] as usize)?;
            let source = reference.pic.planes[c].source(depth);
            let (vx, vy) = (m.v[i].x as i32, m.v[i].y as i32);
            let (x, y) = (split(p.x, vx, sx), split(p.y, vy, sy));
            let room = &mut *self.predicted;
            if x.1 | y.1 == 0
                && reference.pic.depth[c.min(1)] == depth
                && self.h.single_identity(m, i, c)
            {
                let dst = &mut self.pic.planes[c];
                let out = dst.data.from(p.y / sy * dst.stride + p.x / sx);
                source.direct((x.0, y.0), (w, h), room, (out, dst.stride));
                return Some(());
            }
            if c == 0 {
                source.luma(4 * p.x as i32 + vx, 4 * p.y as i32 + vy, (w, h), (room, i))
            } else {
                source.chroma(x, y, (w, h), (room, i))
            }
        }
        self.write_prediction(p, m, sampling)
    }
    fn write_prediction(&mut self, p: &Part, m: Motion, sampling: Sampling) -> Option<()> {
        let used = m.refs.map(|r| r >= 0);
        let Sampling { c, sub, depth } = sampling;
        let (sx, sy) = sub;
        let (w, h) = (p.w / sx, p.h / sy);
        let plane = &mut self.pic.planes[c];
        let stride = plane.stride;
        let out = plane.data.from(p.y / sy * stride + p.x / sx);
        let [a, b] = &self.predicted.lists;
        let denom = self.h.denom[c.min(1)];
        let weight = |i: usize| self.h.weights[i].get(m.refs[i] as usize).map(|w| w[c]);
        match (used, self.h.weighted) {
            ([true, true], false) => predict::average(out, stride, a, b, w, h, depth),
            ([true, true], true) => {
                let weights = [weight(0)?, weight(1)?];
                predict::blended(out, stride, (a, b), (w, h), depth, denom, weights)
            }
            ([first, _], weighted) => {
                let (a, i) = if first { (a, 0) } else { (b, 1) };
                if weighted {
                    predict::weighted(out, stride, a, (w, h), depth, denom, weight(i)?)
                } else {
                    predict::single(out, stride, a, w, h, depth)
                }
            }
        }
        Some(())
    }

    fn partition_mode(&mut self, l: usize, skip: bool) -> usize {
        if skip || self.r.bin(PART) {
            0
        } else if l == self.s.min {
            if self.r.bin(PART + 1) {
                1
            } else if l == 3 || self.r.bin(PART + 2) {
                2
            } else {
                3
            }
        } else {
            let rows = self.r.bin(PART + 1);
            let mode = if rows { 1 } else { 2 };
            if !self.s.amp || self.r.bin(PART + 3) {
                mode
            } else {
                2 + 2 * mode + self.r.bypass() as usize
            }
        }
    }
    /// Prediction units of an inter coding unit. Returns whether residual
    /// data may follow without a flag and the partition mode.
    pub fn inter_block(
        &mut self,
        (x, y): (usize, usize),
        l: usize,
        depth: usize,
        skip: bool,
    ) -> Option<(bool, usize)> {
        let n = 1 << l;
        let mode = self.partition_mode(l, skip);
        let (half, quarter) = (n / 2, n / 4);
        let parts: &[[usize; 4]] = match mode {
            0 => &[[0, 0, n, n]],
            1 => &[[0, 0, n, half], [0, half, n, half]],
            2 => &[[0, 0, half, n], [half, 0, half, n]],
            3 => &[
                [0, 0, half, half],
                [half, 0, half, half],
                [0, half, half, half],
                [half, half, half, half],
            ],
            4 => &[[0, 0, n, quarter], [0, quarter, n, n - quarter]],
            5 => &[[0, 0, n, n - quarter], [0, n - quarter, n, quarter]],
            6 => &[[0, 0, quarter, n], [quarter, 0, n - quarter, n]],
            _ => &[[0, 0, n - quarter, n], [n - quarter, 0, quarter, n]],
        };
        self.decode_parts((x, y, n), parts, mode, (skip, depth))
    }
    fn decode_parts(
        &mut self,
        (x, y, n): (usize, usize, usize),
        parts: &[[usize; 4]],
        mode: usize,
        (skip, depth): (bool, usize),
    ) -> Option<(bool, usize)> {
        let mut merged = false;
        for (index, &[dx, dy, w, h]) in parts.iter().enumerate() {
            let p = Part {
                x: x + dx,
                y: y + dy,
                w,
                h,
                cb: (x, y, n),
                mode,
                index,
            };
            self.pic.mark([p.x, p.y, w, h], Canvas::PARTS);
            merged = self.block(&p, skip, depth)?;
        }
        Some((mode == 0 && merged, mode))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_chroma_vectors_preserve_fractional_position() {
        assert_eq!(split(8, -1, 2), (3, 7));
        assert_eq!(split(8, -1, 1), (7, 6));
        assert_eq!(split(8, -8, 2), (3, 0));
    }

    #[test]
    fn scaled_vectors_keep_zero_distance_and_saturate_at_both_limits() {
        let v = Vector {
            x: 30000,
            y: -30000,
        };
        assert_eq!(v.scale(0, 20), v);
        assert_eq!(
            v.scale(1, 127),
            Vector {
                x: i16::MAX,
                y: i16::MIN
            }
        );
        assert_eq!(
            v.scale(1, -128),
            Vector {
                x: i16::MIN,
                y: i16::MAX
            }
        );
    }
}

#[test]
fn single_prediction_needs_an_identity_weight_and_whole_plane_samples() {
    let mut h = Slice::default();
    let mut m = Motion::INTRA;
    m.refs[1] = 0;
    assert!(h.single_identity(m, 1, 0));
    h.weighted = true;
    h.denom = [2, 3];
    assert!(!h.single_identity(m, 1, 0));
    h.weights[1].push([(4, 0), (8, 1), (7, 0)]);
    assert!(h.single_identity(m, 1, 0));
    assert!(!h.single_identity(m, 1, 1));
    assert!(!h.single_identity(m, 1, 2));
    m.refs[0] = 0;
    assert!(!h.single_identity(m, 1, 0));
    // One luma sample left is half a sample on subsampled chroma.
    assert_eq!(split(0, -4, 1), (-1, 0));
    assert_eq!(split(0, -4, 2), (-1, 4));
}
