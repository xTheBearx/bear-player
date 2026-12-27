pub struct Plane {
    pub mbaff: bool,
    pub max: i32,
    pub first: usize,
    pub unit: usize,
    pub start: usize,
    pub w: usize,
    pub data: Vec<u16>,
    pub counts: Vec<usize>,
    pub modes: Vec<usize>,
}
impl Plane {
    pub fn new(w: usize, h: usize, depth: usize) -> Self {
        Self {
            w,
            mbaff: false,
            first: 0,
            unit: 16,
            start: 0,
            max: (256 << depth) - 1,
            data: vec![128 << depth; w * h],
            counts: vec![0; w * h / 16],
            modes: vec![2; w * h / 16],
        }
    }
    pub fn index(&self, x: usize, y: usize) -> usize {
        y / 4 * (self.w / 4) + x / 4
    }
    fn available(&self, x: usize, y: usize) -> bool {
        y / self.unit * (self.w / self.unit) + x / self.unit >= self.first
    }
    pub fn left(&self, x: usize, y: usize) -> bool {
        x > 0 && self.available(x - 1, y)
    }
    pub fn above(&self, x: usize, y: usize) -> bool {
        y > self.start && self.available(x, y - 1)
    }
    pub fn neighbors(&self, x: usize, y: usize, modes: bool) -> usize {
        let i = self.index(x, y);
        let v = if modes { &self.modes } else { &self.counts };
        let a = if self.left(x, y) {
            Some(v[i - 1])
        } else {
            None
        };
        let b = if self.above(x, y) {
            Some(v[i - self.w / 4])
        } else {
            None
        };
        match (a, b) {
            (Some(l), Some(t)) => {
                if modes {
                    l.min(t)
                } else {
                    (l + t + 1) / 2
                }
            }
            _ if modes => 2,
            _ => a.or(b).unwrap_or(0),
        }
    }
    pub fn add(&mut self, x: usize, y: usize, block: [i32; 16]) {
        for i in 0..16 {
            let v = &mut self.data[(y + i / 4) * self.w + x + i % 4];
            *v = (*v as i32 + block[i]).clamp(0, self.max) as u16
        }
    }
    pub fn predict(&mut self, x: usize, y: usize, n: usize, mode: usize) -> Option<()> {
        self.predict_block(x, y, n, mode, false)
    }
    pub fn predict_block(
        &mut self,
        x: usize,
        y: usize,
        n: usize,
        mut mode: usize,
        big: bool,
    ) -> Option<()> {
        let mut top = [(self.max + 1) / 2; 18];
        let mut left = top;
        let p = y * self.w + x;
        if x > 0 && y > self.start && self.available(x - 1, y - 1) {
            top[0] = self.data[p - self.w - 1] as i32;
            left[0] = top[0]
        }
        if self.above(x, y) {
            for j in 0..n {
                top[j + 1] = self.data[p - self.w + j] as i32
            }
        }
        if self.left(x, y) {
            for j in 0..n {
                left[j + 1] = self.data[p + j * self.w - 1] as i32
            }
        }
        if n == 4 {
            let available = !(self.mbaff && y % 32 == 16 && x % 16 == 12)
                && self.above(x + n, y)
                && x + 8 <= self.w
                && !(x % 16 == 12 && y % 16 != 0 || x % 8 == 4 && y % 8 == 4);
            for i in 0..4 {
                top[5 + i] = if available {
                    self.data[p - self.w + 4 + i] as i32
                } else {
                    top[4]
                };
                left[5 + i] = left[4]
            }
        }
        if big {
            let right = !(self.mbaff && y % 32 == 16 && x % 16 == 8)
                && self.above(x + n, y)
                && x + 16 <= self.w
                && !(y % 16 == 8 && x % 16 == 8);
            for i in 9..=17 {
                top[i] = if right {
                    self.data[p - self.w + (i - 1).min(15)] as i32
                } else {
                    top[8]
                };
                left[i] = left[8]
            }
            let tl = (top[1] + 2 * top[0] + left[1] + 2) / 4;
            if x == 0 || y == self.start || !self.available(x - 1, y - 1) {
                top[0] = top[1];
                left[0] = left[1]
            }
            for (e, limit) in [(&mut top, 16), (&mut left, 8)] {
                let old = *e;
                for i in 1..=limit {
                    e[i] = (old[i - 1] + 2 * old[i] + old[i + 1] + 2) / 4
                }
                if x > 0 && y > self.start && self.available(x - 1, y - 1) {
                    e[0] = tl
                }
                for i in limit + 1..18 {
                    e[i] = e[limit]
                }
            }
        }
        if n == 8 && !big {
            mode = *[2, 1, 0, 3].get(mode)?
        }
        let gradient = |edge: &[i32]| -> i32 {
            let mut g = 0;
            for i in 1..=n / 2 {
                g += i as i32 * (edge[n / 2 + i] - edge[n / 2 - i])
            }
            if n == 8 {
                (17 * g + 16) >> 5
            } else {
                (5 * g + 32) >> 6
            }
        };
        let (b, c) = (gradient(&top), gradient(&left));
        let avg = |a: i32, b: i32| (a + b + 1) >> 1;
        let mix = |a: i32, b: i32, c: i32| (a + 2 * b + c + 2) >> 2;
        let edge = |i: i32| {
            if i >= 0 {
                top[i as usize]
            } else {
                left[(-i) as usize]
            }
        };
        let across = |i: i32| mix(edge(i - 1), edge(i), edge(i + 1));
        for j in 0..n {
            for i in 0..n {
                let (u, v) = (i as i32, j as i32);
                let val = match mode {
                    0 => top[i + 1],
                    1 => left[j + 1],
                    2 => {
                        let k = if n == 8 && !big { 4 } else { n };
                        let tx = i / k * k;
                        let ly = j / k * k;
                        let a = top[tx + 1..tx + 1 + k].iter().sum::<i32>();
                        let d = left[ly + 1..ly + 1 + k].iter().sum::<i32>();
                        let k = k as i32;
                        match (self.left(x, y), self.above(x, y)) {
                            (false, false) => (self.max + 1) / 2,
                            (true, false) => (d + k / 2) / k,
                            (false, true) => (a + k / 2) / k,
                            _ if tx > ly => (a + k / 2) / k,
                            _ if ly > tx => (d + k / 2) / k,
                            _ => (a + d + k) / (2 * k),
                        }
                    }
                    3 if n > 4 && !big => {
                        (16 * (top[n] + left[n])
                            + b * (u + 1 - n as i32 / 2)
                            + c * (v + 1 - n as i32 / 2)
                            + 16)
                            >> 5
                    }
                    3 => mix(top[i + j + 1], top[i + j + 2], top[(i + j + 3).min(2 * n)]),
                    4 => across(u - v),
                    5 | 6 => {
                        let (z, sign) = if mode == 5 {
                            (2 * u - v, 1)
                        } else {
                            (2 * v - u, -1)
                        };
                        if z < 0 {
                            across((z + 1) * sign)
                        } else if z % 2 == 0 {
                            avg(edge(sign * z / 2), edge(sign * (z / 2 + 1)))
                        } else {
                            across(sign * (z / 2 + 1))
                        }
                    }
                    7 | 8 => {
                        let (z, e) = if mode == 7 {
                            (2 * i + j, top)
                        } else {
                            (2 * j + i, left)
                        };
                        let k = 1 + z / 2;
                        if z % 2 == 0 {
                            avg(e[k], e[k + 1])
                        } else {
                            mix(e[k], e[k + 1], e[k + 2])
                        }
                    }
                    _ => return None,
                };
                self.data[p + j * self.w + i] = val.clamp(0, self.max) as u16
            }
        }
        Some(())
    }
}
impl Plane {
    pub fn motion(
        &mut self,
        prev: &Self,
        x: usize,
        y: usize,
        width: usize,
        height: usize,
        chroma: bool,
        mut mv: [i32; 2],
        field: Option<(usize, usize)>,
    ) {
        let step = if field.is_some() { 2 } else { 1 };
        let (parity, reference) = field.unwrap_or_default();
        if chroma {
            mv[1] += 2 * (parity as i32 - reference as i32)
        }
        let at = |x: i32, y: i32| {
            prev.data[(y.clamp(0, (prev.data.len() / prev.w / step - 1) as i32) as usize * step
                + reference)
                * prev.w
                + x.clamp(0, prev.w as i32 - 1) as usize] as i32
        };
        let kernel = [1, -5, 20, 20, -5, 1];
        let horizontal = |x, y| {
            kernel
                .iter()
                .enumerate()
                .map(|(i, &k)| k * at(x + i as i32 - 2, y))
                .sum::<i32>()
        };
        let half = |x: i32, y: i32| {
            let (a, b) = (x >> 1, y >> 1);
            match (x & 1, y & 1) {
                (0, 0) => at(a, b),
                (1, 0) => ((horizontal(a, b) + 16) >> 5).clamp(0, self.max),
                (0, 1) => ((kernel
                    .iter()
                    .enumerate()
                    .map(|(i, &k)| k * at(a, b + i as i32 - 2))
                    .sum::<i32>()
                    + 16)
                    >> 5)
                    .clamp(0, self.max),
                _ => ((kernel
                    .iter()
                    .enumerate()
                    .map(|(i, &k)| k * horizontal(a, b + i as i32 - 2))
                    .sum::<i32>()
                    + 512)
                    >> 10)
                    .clamp(0, self.max),
            }
        };
        for line in y..y + height {
            let n = if chroma { 8 } else { 16 };
            let j = if field.is_some() {
                line / (2 * n) * n + line % n
            } else {
                line
            };
            for i in x..x + width {
                let v = if chroma {
                    let (a, b) = (i as i32 + (mv[0] >> 3), j as i32 + (mv[1] >> 3));
                    let (u, v) = (mv[0] & 7, mv[1] & 7);
                    ((8 - v) * ((8 - u) * at(a, b) + u * at(a + 1, b))
                        + v * ((8 - u) * at(a, b + 1) + u * at(a + 1, b + 1))
                        + 32)
                        >> 6
                } else {
                    let (u, v) = (i as i32 * 4 + mv[0], j as i32 * 4 + mv[1]);
                    if u & v & 1 != 0 {
                        (half((u >> 2) * 2 + 1, ((v + 1) >> 2) * 2)
                            + half(((u + 1) >> 2) * 2, (v >> 2) * 2 + 1)
                            + 1)
                            / 2
                    } else {
                        (half(u >> 1, v >> 1) + half((u + 1) >> 1, (v + 1) >> 1) + 1) / 2
                    }
                };
                self.data[line * self.w + i] = v as u16
            }
        }
    }
}
