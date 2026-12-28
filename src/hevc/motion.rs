// ITU-T H.265 8.5.3. Motion vectors use quarter-luma sample units.
use super::*;
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Vector {
    pub poc: i32,
    dx: i32,
    dy: i32,
}
pub type Motion = [Option<Vector>; 2];
type Block = (usize, usize, usize, usize);
const Y: [[i32; 8]; 4] = [
    [0, 0, 0, 64, 0, 0, 0, 0],
    [-1, 4, -10, 58, 17, -5, 1, 0],
    [-1, 4, -11, 40, 40, -11, 4, -1],
    [0, 1, -5, 17, 58, -10, 4, -1],
];
const C: [[i32; 4]; 8] = [
    [0, 64, 0, 0],
    [-2, 58, 10, -2],
    [-4, 54, 16, -2],
    [-6, 46, 28, -4],
    [-4, 36, 36, -4],
    [-4, 28, 46, -6],
    [-2, 16, 54, -4],
    [-2, 10, 58, -2],
];
fn sample(p: &Plane, x: usize, y: usize, v: Vector, d: usize, depth: usize) -> i32 {
    let taps = |a: i32| -> &[i32] {
        if d == 1 {
            &Y[(a & 3) as usize]
        } else {
            &C[(a & 7) as usize]
        }
    };
    let x = x as i32 + (v.dx >> (1 + d));
    let y = y as i32 + (v.dy >> (1 + d));
    let get = |x: i32, y: i32| {
        p.data[y.clamp(0, p.h as i32 - 1) as usize * p.w + x.clamp(0, p.w as i32 - 1) as usize]
    };
    let u = taps(v.dx);
    let a = u.len() as i32 / 2 - 1;
    let row = |y| {
        if u[a as usize] == 64 {
            get(x, y) << (14 - depth)
        } else {
            u.iter()
                .enumerate()
                .map(|(i, k)| k * get(x + i as i32 - a, y))
                .sum::<i32>()
                >> (depth - 8)
        }
    };
    let t = taps(v.dy);
    if t[a as usize] == 64 {
        row(y)
    } else {
        t.iter()
            .enumerate()
            .map(|(i, k)| k * row(y + i as i32 - a))
            .sum::<i32>()
            >> 6
    }
}
impl Vector {
    fn scale(self, from: i32, now: i32, target: i32) -> Self {
        let td = from.saturating_sub(self.poc).clamp(-128, 127);
        let tb = now.saturating_sub(target).clamp(-128, 127);
        let f = |v: i32| {
            if td == 0 || td == tb {
                return v;
            }
            let tx = (16384 + td.abs() / 2) / td;
            let a = ((tb * tx + 32) >> 6).clamp(-4096, 4095) * v;
            (a.signum() * ((a.abs() + 127) >> 8)).clamp(-32768, 32767)
        };
        Self {
            poc: target,
            dx: f(self.dx),
            dy: f(self.dy),
        }
    }
}
fn delta(r: &mut Reader) -> Option<[i32; 2]> {
    let mut v = [r.bin(MVD)? as i32, r.bin(MVD)? as i32];
    for a in &mut v {
        if *a != 0 {
            *a += r.bin(MVD + 1)? as i32
        }
    }
    for a in &mut v {
        if *a == 2 {
            let mut k = 1;
            while r.bypass()? != 0 {
                k += 1;
                if k > 16 {
                    return None;
                }
            }
            *a = (1 << k) + r.raw(k)? as i32;
        }
        if *a != 0 && r.bypass()? != 0 {
            *a = -*a
        }
    }
    Some(v)
}
impl Frame<'_> {
    fn ref_pic(&self, poc: i32) -> Option<&Picture> {
        self.refs.iter().rev().find(|a| a.0 == poc).map(|a| &a.1)
    }
    fn neighbors(&self, (x, y, w, h): Block) -> [Option<Motion>; 5] {
        [
            (x, y + h),
            (x + w, y),
            (x + w + 1, y),
            (x, y + h + 1),
            (x, y),
        ]
        .map(|(a, b)| {
            if a == 0 || b == 0 || a > self.s.w || b > self.s.h {
                return None;
            }
            let cell = self.pic.cell(a - 1, b - 1);
            if cell.region != self.h.first + 1 {
                return None;
            }
            let m = cell.mv;
            (m != [None; 2]).then_some(m)
        })
    }
    fn temporal(&self, (x, y, w, h): Block, list: usize, target: i32) -> Option<Vector> {
        if !self.h.temporal {
            return None;
        }
        // H.265 8.5.3.2.8 uses the flag value, the complement of the list index.
        let (col, poc) = self.h.col?;
        let pic = self.ref_pic(poc)?;
        let choice = if self.h.refs.iter().flatten().all(|p| *p <= self.h.poc) {
            list
        } else {
            1 - col
        };
        for (a, b) in [(x + w, y + h), (x + w / 2, y + h / 2)] {
            if a >= self.s.w || b >= self.s.h || b >> self.s.ctb != y >> self.s.ctb {
                continue;
            }
            let m = pic.cell(a & !15, b & !15).mv;
            if let Some(v) = m[choice].or(m[1 - choice]) {
                return Some(v.scale(poc, self.h.poc, target));
            }
        }
        None
    }
    fn merge(&self, b: Block, idx: usize, no_left: bool, no_top: bool) -> Option<Motion> {
        let [mut a, mut t, r, l, tl] = self.neighbors(b);
        if no_left {
            a = None
        }
        if no_top {
            t = None
        }
        let mut v = Vec::with_capacity(5);
        for (m, ok) in [
            (a, true),
            (t, t != a),
            (r, r != t),
            (l, l != a),
            (tl, tl != a && tl != t),
        ] {
            if let Some(m) = m
                && ok
                && v.len() < 4
            {
                v.push(m)
            }
        }
        let refs = &self.h.refs;
        if v.len() <= idx && self.h.temporal {
            let mv = std::array::from_fn(|i| self.temporal(b, i, *refs[i].first()?));
            if mv != [None; 2] {
                v.push(mv)
            }
        }
        let n = v.len();
        if self.h.kind == 0 && n <= idx {
            for (i, j) in [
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
            ] {
                if i >= n || j >= n {
                    break;
                }
                if let (Some(x), Some(y)) = (v[i][0], v[j][1])
                    && x != y
                {
                    v.push([Some(x), Some(y)])
                }
                if v.len() > idx {
                    break;
                }
            }
        }
        if let Some(m) = v.get(idx) {
            return Some(*m);
        }
        let k = idx - v.len();
        let k = if refs.iter().take(2 - self.h.kind).all(|l| l.len() > k) {
            k
        } else {
            0
        };
        Some(std::array::from_fn(|i| {
            Some(Vector {
                poc: *refs[i].get(k)?,
                ..Default::default()
            })
        }))
    }
    fn predictor(&self, b: Block, i: usize, poc: i32, idx: usize) -> Vector {
        let [a, t, r, l, tl] = self.neighbors(b);
        let select = |group: &[Option<Motion>], scaled: bool| {
            group.iter().flatten().find_map(|m| {
                [m[i], m[1 - i]]
                    .into_iter()
                    .flatten()
                    .find(|v| scaled || v.poc == poc)
                    .map(|v| v.scale(self.h.poc, self.h.poc, poc))
            })
        };
        let left = [l, a];
        let top = [r, t, tl];
        let mut v = vec![];
        if let Some(m) = select(&left, false).or_else(|| select(&left, true)) {
            v.push(m)
        }
        if let Some(m) = select(&top, false)
            && v.first() != Some(&m)
        {
            v.push(m)
        }
        if l.is_none()
            && a.is_none()
            && let Some(m) = select(&top, true)
            && v.first() != Some(&m)
        {
            v.push(m)
        }
        v.get(idx)
            .copied()
            .or_else(|| {
                if idx == v.len() {
                    self.temporal(b, i, poc)
                } else {
                    None
                }
            })
            .unwrap_or(Vector {
                poc,
                ..Default::default()
            })
    }
    fn predict_block(&mut self, b: Block, m: Motion) -> Option<()> {
        let (x, y, w, h) = b;
        let depth = self.s.depth;
        for c in 0..3 {
            let d = if c == 0 { 1 } else { 2 };
            let mut pred = vec![0; w * h / (d * d)];
            let mut offset = 0;
            let scale = 14 - depth + self.h.denom[c];
            for (i, entry) in m.into_iter().enumerate() {
                let Some(v) = entry else { continue };
                let idx = self.h.refs[i].iter().position(|&p| p == v.poc)?;
                let (weight, add) = self.h.weights[i].get(idx).map_or((1, 0), |w| w[c]);
                offset += add << scale;
                let p = &self.ref_pic(v.poc)?.planes[c];
                for j in 0..h / d {
                    for i in 0..w / d {
                        pred[j * (w / d) + i] +=
                            weight * sample(p, x / d + i, y / d + j, v, d, depth)
                    }
                }
            }
            let p = &mut self.pic.planes[c];
            let shift = scale + usize::from(m.iter().all(Option::is_some));
            for (index, v) in pred.into_iter().enumerate() {
                let a = x / d + index % (w / d);
                let j = y / d + index / (w / d);
                p.data[j * p.w + a] =
                    ((v + offset + (1 << (shift - 1))) >> shift).clamp(0, (1 << depth) - 1);
                p.done[(j / 4) * (p.w / 4) + a / 4] = if self.p.constrained { 0 } else { p.region };
            }
        }
        for j in (y..y + h).step_by(4) {
            for i in (x..x + w).step_by(4) {
                let cell = &mut self.pic.grid[j / 4 * self.pic.cols + i / 4];
                cell.mv = m;
                cell.mode = 1;
                cell.edge = [i == x, j == y];
            }
        }
        Some(())
    }
    fn explicit(&self, r: &mut Reader, b: Block, depth: usize) -> Option<Motion> {
        let both = self.h.kind == 0 && b.2 + b.3 != 12 && r.bin(IDC + depth)? != 0;
        let list = if !both && self.h.kind == 0 {
            r.bin(IDC + 4)?
        } else {
            0
        };
        let mut mv = [None; 2];
        for i in 0..2 {
            if !both && list != i {
                continue;
            }
            let refs = &self.h.refs[i];
            let mut j = 0;
            while j + 1 < refs.len() && (if j < 2 { r.bin(REF + j)? } else { r.bypass()? }) != 0 {
                j += 1
            }
            let poc = *refs.get(j)?;
            let d = if i == 1 && both && self.h.mvd_zero {
                [0, 0]
            } else {
                delta(r)?
            };
            let mut v = self.predictor(b, i, poc, r.bin(MVP)?);
            v.dx = (v.dx + d[0]) as i16 as i32;
            v.dy = (v.dy + d[1]) as i16 as i32;
            mv[i] = Some(v)
        }
        Some(mv)
    }
    pub fn inter_block(
        &mut self,
        r: &mut Reader,
        x: usize,
        y: usize,
        l: usize,
        skip: bool,
    ) -> Option<()> {
        let n = 1 << l;
        let full = skip || r.bin(PART)? != 0;
        let mut blocks = vec![(x, y, n, n)];
        if !full {
            let hor = r.bin(PART + 1)? != 0;
            if !hor && l == self.s.min && l > 3 && r.bin(PART + 2)? == 0 {
                blocks = (0..4)
                    .map(|i| (x + i % 2 * (n / 2), y + i / 2 * (n / 2), n / 2, n / 2))
                    .collect();
            } else {
                let k = if l > self.s.min && self.s.amp && r.bin(PART + 3)? == 0 {
                    n / 4 * (1 + 2 * r.bypass()?)
                } else {
                    n / 2
                };
                blocks = if hor {
                    vec![(x, y, n, k), (x, y + k, n, n - k)]
                } else {
                    vec![(x, y, k, n), (x + k, y, n - k, n)]
                }
            }
        }
        let mut merged = false;
        for (part, &b) in blocks.iter().enumerate() {
            merged = skip || r.bin(MERGE)? != 0;
            let mut m = if merged {
                let mut k = 0;
                if self.h.merge > 1 && r.bin(MERGEI)? != 0 {
                    k = 1;
                    while k + 1 < self.h.merge && r.bypass()? != 0 {
                        k += 1
                    }
                }
                let single = self.p.parallel > 2 && n == 8;
                let second = !single && blocks.len() == 2 && part == 1;
                self.merge(
                    if single { (x, y, n, n) } else { b },
                    k,
                    second && b.0 != x,
                    second && b.1 != y,
                )?
            } else {
                self.explicit(r, b, self.s.ctb - l)?
            };
            if b.2 + b.3 == 12 && m[0].is_some() {
                m[1] = None
            }
            self.predict_block(b, m)?;
        }
        self.small = !full && self.s.max_split[0] == 0;
        self.pic.fill(x, y, n, |c| {
            c.tu = n;
            c.skip = skip;
            c.loss = self.loss
        });
        if !skip && (full && merged || r.bin(ROOT)? != 0) {
            self.transform(r, x, y, l, 0, [true; 2])?
        }
        Some(())
    }
}

pub fn different(a: Motion, b: Motion) -> bool {
    let close = |x: Option<Vector>, y: Option<Vector>| match (x, y) {
        (Some(x), Some(y)) => x.poc == y.poc && (x.dx - y.dx).abs() < 4 && (x.dy - y.dy).abs() < 4,
        (None, None) => true,
        _ => false,
    };
    !(close(a[0], b[0]) && close(a[1], b[1]) || close(a[0], b[1]) && close(a[1], b[0]))
}
