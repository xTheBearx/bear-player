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
impl Worker<'_> {
    fn neighbour(&self, p: &Part, x: isize, y: isize) -> Option<Motion> {
        let (cx, cy, n) = p.cb;
        if x < 0 || y < 0 {
            return None;
        }
        let (ux, uy) = (x as usize, y as usize);
        let inside = ux >= cx && uy >= cy && ux < cx + n && uy < cy + n;
        let known = if inside {
            // The third quarter follows the second one.
            !(2 * p.w == n && 2 * p.h == n && p.index == 1 && p.y + p.h <= uy && p.x + p.w > ux)
        } else {
            self.known(p.x, p.y, x, y)
        };
        let m = known.then(|| self.pic.motion.all()[self.pic.cell(ux, uy)])?;
        m.inter().then_some(m)
    }
    fn temporal(&self, p: &Part, list: usize, index: usize) -> Option<Vector> {
        let (from, i) = self.h.col?;
        let source = self.refs[from].get(i)?;
        let current = self.refs[list].get(index)?;
        let read = |x: usize, y: usize| -> Option<Vector> {
            let (x, y) = (x & !15, y & !15);
            let cell = source.pic.cell(x, y);
            if cell >= source.pic.motion.len() {
                return None;
            }
            source.pic.rows.wait((y >> source.pic.ctb) + 1);
            let m = *source.pic.motion.get(cell);
            if !m.inter() {
                return None;
            }
            let side = if m.refs[0] < 0 {
                1
            } else if m.refs[1] < 0 {
                0
            } else if self.forward {
                list
            } else {
                1 - from
            };
            let slice = source.pic.slice_at(x, y)?;
            let (poc, long) = slice.refs[side][m.refs[side] as usize];
            if long != current.long {
                return None;
            }
            let (a, b) = (
                source.pic.poc.wrapping_sub(poc),
                self.h.poc.wrapping_sub(current.pic.poc),
            );
            Some(if long || a == b {
                m.v[side]
            } else {
                m.v[side].scale(a, b)
            })
        };
        let (x, y) = (p.x + p.w, p.y + p.h);
        let near = p.y >> self.s.ctb == y >> self.s.ctb && x < self.s.w && y < self.s.h;
        near.then(|| read(x, y))
            .flatten()
            .or_else(|| read(p.x + p.w / 2, p.y + p.h / 2))
    }

    fn temporal_candidate(&self, p: &Part, both: bool) -> Option<Motion> {
        self.h.col?;
        let mut m = Motion::INTRA;
        for i in 0..if both { 2 } else { 1 } {
            if let Some(v) = self.temporal(p, i, 0) {
                m.v[i] = v;
                m.refs[i] = 0
            }
        }

        m.inter().then_some(m)
    }
    fn merge(&self, part: &Part, index: usize) -> Motion {
        let mut p = *part;
        let level = self.p.parallel;
        if level > 2 && p.cb.2 == 8 {
            (p.x, p.y, p.w, p.h) = (p.cb.0, p.cb.1, 8, 8);
            p.index = 0;
            p.mode = 0
        }
        let mut list = [Motion::INTRA; 6];

        let mut n = self.spatial_candidates(&p, index, &mut list);
        if n > index {
            return list[index];
        }
        let both = self.h.kind == 0;

        if let Some(m) = self.temporal_candidate(&p, both) {
            if n == index {
                return m;
            }
            list[n] = m;
            n += 1;
        }
        if both && n > 1 && n < self.h.merge {
            let base = n;
            for (a, b) in [
                (0, 1),
                (1, 0),
                (0, 2),
                (2, 0),
                (1, 2),
                (2, 1),
                (0, 3),
                (3, 0),
                (1, 3),
                (3, 1),
                (2, 3),
                (3, 2),
            ]
            .into_iter()
            .take(base * (base - 1))
            {
                let (p, q) = (list[a], list[b]);
                if p.refs[0] < 0 || q.refs[1] < 0 {
                    continue;
                }
                if self.count(0, p.refs[0]) != self.count(1, q.refs[1]) || p.v[0] != q.v[1] {
                    let m = Motion {
                        v: [p.v[0], q.v[1]],
                        refs: [p.refs[0], q.refs[1]],
                    };
                    list[n] = m;
                    n += 1;
                    if n > index {
                        return m;
                    }
                    if n == self.h.merge {
                        break;
                    }
                }
            }
        }
        let refs = if both {
            self.h.count[0].min(self.h.count[1])
        } else {
            self.h.count[0]
        };
        let i = index - n;
        let i = if i < refs { i as i8 } else { 0 };
        Motion {
            v: Default::default(),
            refs: [i, if both { i } else { -1 }],
        }
    }

    fn spatial_candidates(&self, p: &Part, index: usize, list: &mut [Motion; 6]) -> usize {
        let level = self.p.parallel;
        let (x, y, w, h) = (p.x as isize, p.y as isize, p.w as isize, p.h as isize);
        let get = |nx: isize, ny: isize| {
            if x >> level == nx >> level && y >> level == ny >> level {
                return None;
            }
            self.neighbour(p, nx, ny)
        };
        let second = p.index == 1;

        let mut n = 0;
        let mut push = |m: Motion| {
            list[n] = m;
            n += 1;
            n > index
        };
        let a1 = if second && matches!(p.mode, 2 | 6 | 7) {
            None
        } else {
            get(x - 1, y + h - 1)
        };
        if let Some(m) = a1
            && push(m)
        {
            return index + 1;
        }
        let b1 = if second && matches!(p.mode, 1 | 4 | 5) {
            None
        } else {
            get(x + w - 1, y - 1)
        };

        if let Some(m) = b1.filter(|_| b1 != a1)
            && push(m)
        {
            return index + 1;
        }
        let b0 = get(x + w, y - 1);
        if let Some(m) = b0.filter(|_| b0 != b1)
            && push(m)
        {
            return index + 1;
        }
        let a0 = get(x - 1, y + h);
        if let Some(m) = a0.filter(|_| a0 != a1)
            && push(m)
        {
            return index + 1;
        }
        if n < 4
            && let Some(m) = get(x - 1, y - 1)
            && Some(m) != a1
            && Some(m) != b1
        {
            list[n] = m;
            n += 1;
        }
        n
    }
    /// Picture order count of a reference in the current slice.
    fn count(&self, list: usize, index: i8) -> i32 {
        self.table[list][index as usize & 15].0
    }
    fn predictor(&self, p: &Part, list: usize, index: usize, second: bool) -> Vector {
        let (poc, long) = self.table[list][index];
        let (x, y, w, h) = (p.x as isize, p.y as isize, p.w as isize, p.h as isize);
        let same = |m: &Motion| {
            [list, 1 - list]
                .into_iter()
                .find(|&l| m.refs[l] >= 0 && self.count(l, m.refs[l]) == poc)
                .map(|l| m.v[l])
        };
        let scaled = |m: &Motion| {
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
        };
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
        if b == a {
            b = None
        }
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
    fn explicit(&mut self, p: &Part, depth: usize) -> Option<Motion> {
        let both = self.h.kind == 0;
        let lists = if !both {
            [true, false]
        } else if p.w + p.h != 12 && self.r.bin(IDC + depth) {
            [true; 2]
        } else if self.r.bin(IDC + 4) {
            [false, true]
        } else {
            [true, false]
        };
        let mut m = Motion::INTRA;
        for i in 0..2 {
            if !lists[i] {
                continue;
            }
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
            let (w, h) = (p.w / sx, p.h / sy);
            let mut used = [false; 2];
            for i in 0..2 {
                if m.refs[i] < 0 {
                    continue;
                }
                used[i] = true;
                let reference = self.refs[i].get(m.refs[i] as usize)?;
                let plane = &reference.pic.planes[c];
                let source = predict::Source {
                    data: &plane.data,
                    stride: plane.stride,
                    w: plane.w,
                    h: plane.h,
                    depth,
                };
                let (vx, vy) = (m.v[i].x as i32, m.v[i].y as i32);
                let room = &mut *self.predicted;
                if c == 0 {
                    source.luma(4 * p.x as i32 + vx, 4 * p.y as i32 + vy, (w, h), room, i)
                } else {
                    // Vectors are in units of a quarter luma sample.
                    let split = |at: usize, v: i32, sub: usize| {
                        let shift = 2 + sub.ilog2();
                        let eighths = if sub == 1 { 2 * (v & 3) } else { v & 7 };
                        ((at / sub) as i32 + (v >> shift), eighths)
                    };
                    source.chroma(split(p.x, vx, sx), split(p.y, vy, sy), (w, h), room, i)
                }
            }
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
        }
        Some(())
    }
    /// Prediction units of an inter coding unit. Returns whether residual
    /// data may follow without a flag and the partition mode.
    pub fn inter_block(
        &mut self,
        x: usize,
        y: usize,
        l: usize,
        depth: usize,
        skip: bool,
    ) -> Option<(bool, usize)> {
        let n = 1 << l;
        let mode = if skip || self.r.bin(PART) {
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
        };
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
            self.pic.mark(p.x, p.y, w, h, Canvas::PARTS);
            merged = self.block(&p, skip, depth)?;
        }
        Some((mode == 0 && merged, mode))
    }
}
