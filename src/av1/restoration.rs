//! AV1 5.11 and 7.17. Restoration units are signalled at superblock
//! boundaries but reconstructed in stripes offset by eight luma samples.
use super::{Bits, Symbols};
#[derive(Clone, Copy, Default)]
pub(super) struct Header {
    kinds: [usize; 3],
    sizes: [usize; 3],
    display: (usize, usize),
}
impl Header {
    pub fn active(self) -> bool {
        self.kinds != [0; 3]
    }
    pub fn read(b: &mut Bits, sb: usize, display: (usize, usize)) -> Option<Self> {
        let kinds = [b.get(2)?, b.get(2)?, b.get(2)?];
        if kinds == [0; 3] {
            return Some(Self::default());
        }
        let large = sb == 128 || b.flag()?;
        let size = if large { 128 << b.get(1)? } else { 64 };
        let uv = size >> usize::from((kinds[1] != 0 || kinds[2] != 0) && b.flag()?);
        Some(Self {
            kinds,
            sizes: [size, uv, uv],
            display,
        })
    }
}
#[derive(Clone)]
pub(super) struct Model {
    w: [usize; 3],
    g: [usize; 3],
    both: [usize; 4],
}
impl Default for Model {
    fn default() -> Self {
        Self {
            w: [11570, 32768, 0],
            g: [16855, 32768, 0],
            both: [9413, 22581, 32768, 0],
        }
    }
}
impl Model {
    pub fn reset(&mut self) {
        self.w[2] = 0;
        self.g[2] = 0;
        self.both[3] = 0;
    }
}
fn literal(s: &mut Symbols, n: usize) -> Option<i32> {
    let mut v = 0;
    for _ in 0..n {
        v = 2 * v + s.read(&mut [16384, 32768, 0])? as i32;
    }
    Some(v)
}
fn signed(s: &mut Symbols, min: i32, n: i32, k: usize, prev: i32) -> Option<i32> {
    let mut base = 0;
    let mut i = 0usize;
    let v = loop {
        let count = k + i.saturating_sub(1);
        let left = n - base;
        if left <= 3 << count {
            let bits = left.ilog2() as usize;
            let cut = (2 << bits) - left;
            let x = literal(s, bits)?;
            break base
                + if x < cut {
                    x
                } else {
                    2 * x - cut + literal(s, 1)?
                };
        }
        if literal(s, 1)? == 0 {
            break base + literal(s, count)?;
        }
        base += 1 << count;
        i += 1;
    };
    let center = |r: i32| {
        if v > 2 * r {
            v
        } else if v % 2 == 0 {
            r + v / 2
        } else {
            r - (v + 1) / 2
        }
    };
    let r = prev - min;
    Some(
        min + if 2 * r <= n {
            center(r)
        } else {
            n - 1 - center(n - 1 - r)
        },
    )
}
const EPS: [[i64; 2]; 16] = [
    [12, 4],
    [15, 6],
    [18, 8],
    [21, 9],
    [24, 10],
    [29, 11],
    [36, 12],
    [45, 13],
    [56, 14],
    [68, 15],
    [0, 5],
    [0, 8],
    [0, 11],
    [0, 14],
    [30, 0],
    [75, 0],
];
#[derive(Default, Clone, Copy)]
enum Unit {
    #[default]
    None,
    Wiener([[i32; 3]; 2]),
    Guided(usize, [i32; 2]),
}
pub(super) struct Grid {
    header: Header,
    units: [Vec<Unit>; 3],
    prev_w: [[[i32; 3]; 2]; 3],
    prev_g: [[i32; 2]; 3],
}
impl Grid {
    pub fn new(header: Header) -> Self {
        Self {
            header,
            units: Default::default(),
            prev_w: [[[3, -7, 15]; 2]; 3],
            prev_g: [[-32, 31]; 3],
        }
    }
    fn shape(&self, p: usize) -> (usize, usize, usize, usize) {
        let scale = if p == 0 { 1 } else { 2 };
        let (w, h) = self.header.display;
        let (w, h) = (w.div_ceil(scale), h.div_ceil(scale));
        let n = self.header.sizes[p];
        (w, h, ((w + n / 2) / n).max(1), ((h + n / 2) / n).max(1))
    }
    pub fn read(
        &mut self,
        s: &mut Symbols,
        m: &mut Model,
        x: usize,
        y: usize,
        sb: usize,
    ) -> Option<()> {
        for p in 0..3 {
            let kind = self.header.kinds[p];
            if kind == 0 {
                continue;
            }
            let (_, _, cols, rows) = self.shape(p);
            let n = self.header.sizes[p] << usize::from(p != 0);
            if x % n != 0 || y % n != 0 || x / n >= cols || y / n >= rows {
                continue;
            }
            let units = &mut self.units[p];
            if units.is_empty() {
                units.resize(rows * cols, Unit::None)
            }
            let typ = match kind {
                1 => s.read(&mut m.both)?,
                2 => s.read(&mut m.w)?,
                _ => 2 * s.read(&mut m.g)?,
            };
            units[y / n * cols + x / n] = match typ {
                1 => {
                    let mut taps = [[0; 3]; 2];
                    for (pass, t) in taps.iter_mut().enumerate() {
                        for j in usize::from(p != 0)..3 {
                            t[j] = signed(
                                s,
                                [-5, -23, -17][j],
                                16 << j,
                                j + 1,
                                self.prev_w[p][pass][j],
                            )?;
                        }
                    }
                    self.prev_w[p] = taps;
                    Unit::Wiener(taps)
                }
                2 => {
                    let set = literal(s, 4)? as usize;
                    let [a, c] = self.prev_g[p];
                    let a = if EPS[set][0] == 0 {
                        0
                    } else {
                        signed(s, -96, 128, 4, a)?
                    };
                    let c = if EPS[set][1] == 0 {
                        (128 - a).clamp(-32, 95)
                    } else {
                        signed(s, -32, 128, 4, c)?
                    };
                    self.prev_g[p] = [a, c];
                    Unit::Guided(set, [a, c])
                }
                _ => Unit::None,
            };
            debug_assert!(n >= sb);
        }
        Some(())
    }
    pub fn apply(
        &self,
        img: &mut [u16],
        before: &[u16],
        width: usize,
        height: usize,
        depth: usize,
    ) {
        if !self.header.active() {
            return;
        }
        let src = img.to_vec();
        for p in 0..3 {
            if self.units[p].is_empty() {
                continue;
            }
            let (w, h, cols, rows) = self.shape(p);
            let sub = usize::from(p != 0);
            let stride = width >> sub;
            let base = [0, width * height, width * height * 5 / 4][p];
            let size = self.header.sizes[p];
            let offset = 8 >> sub;
            let stripe = 64 >> sub;
            for sy in (0..h + offset).step_by(stripe) {
                let top = sy.saturating_sub(offset);
                let end = (sy + stripe - offset).min(h);
                let row = (sy / size).min(rows - 1);
                let get = |x: i32, y: i32| {
                    let x = x.clamp(0, w as i32 - 1) as usize;
                    let y = y.clamp(0, h as i32 - 1) as usize;
                    if y < top || y >= end {
                        let old = if before.is_empty() { &src[..] } else { before };
                        old[base + y.clamp(top.saturating_sub(2), end + 1) * stride + x] as i32
                    } else {
                        src[base + y * stride + x] as i32
                    }
                };
                for col in 0..cols {
                    let x = col * size;
                    let right = if col + 1 == cols { w } else { x + size };
                    let unit = self.units[p][row * cols + col];
                    if matches!(unit, Unit::None) {
                        continue;
                    }
                    let sample = |i: i32, j: i32| get(i + x as i32, j + top as i32);
                    let (tw, th) = (right - x, end - top);
                    let mut output = |i: usize, j: usize, v: i32| {
                        img[base + (top + j) * stride + x + i] =
                            v.clamp(0, (1 << depth) - 1) as u16;
                    };
                    match unit {
                        Unit::None => (),
                        Unit::Wiener(t) => wiener(t, tw, th, depth, sample, output),
                        Unit::Guided(set, [a, b]) => {
                            let f = guided(0, EPS[set][0], tw, th, depth, &sample);
                            let g = guided(1, EPS[set][1], tw, th, depth, &sample);
                            for j in 0..th {
                                for i in 0..tw {
                                    let orig = sample(i as i32, j as i32) << 4;
                                    let u = f.get(j * tw + i).copied().unwrap_or(orig);
                                    let v = g.get(j * tw + i).copied().unwrap_or(orig);
                                    output(
                                        i,
                                        j,
                                        (a * u + b * orig + (128 - a - b) * v + 1024) >> 11,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
fn wiener(
    t: [[i32; 3]; 2],
    w: usize,
    h: usize,
    depth: usize,
    get: impl Fn(i32, i32) -> i32,
    mut put: impl FnMut(usize, usize, i32),
) {
    let [v, horiz] = t.map(|[a, b, c]| [a, b, c, 128 - 2 * (a + b + c), c, b, a]);
    let shift = if depth == 12 { 5 } else { 3 };
    let offset = 1 << (depth + 6 - shift);
    let mut tmp = vec![0; w * (h + 6)];
    for j in 0..h + 6 {
        for i in 0..w {
            let sum = horiz
                .iter()
                .enumerate()
                .map(|(k, &a)| a * get((i + k) as i32 - 3, j as i32 - 3))
                .sum::<i32>();
            tmp[j * w + i] = ((sum + (1 << (shift - 1))) >> shift).clamp(-offset, 3 * offset - 1);
        }
    }
    for j in 0..h {
        for i in 0..w {
            let sum = v
                .iter()
                .enumerate()
                .map(|(k, &a)| a * tmp[(j + k) * w + i])
                .sum::<i32>();
            put(i, j, (sum + (1 << (13 - shift))) >> (14 - shift));
        }
    }
}
fn guided(
    pass: usize,
    eps: i64,
    w: usize,
    h: usize,
    depth: usize,
    get: &impl Fn(i32, i32) -> i32,
) -> Vec<i32> {
    if eps == 0 {
        return Vec::new();
    }
    let r = 2 - pass as i32;
    let n = if pass == 0 { 25 } else { 9 };
    let den = n * n * eps;
    let scale = ((1 << 20) + den / 2) / den;
    let pitch = w + 2;
    let mut params = vec![(0i32, 0i32); pitch * (h + 2)];
    let round = |x: i64, k: usize| if k == 0 { x } else { (x + (1 << (k - 1))) >> k };
    for j in (0..h + 2).step_by(2 - pass) {
        for i in 0..w + 2 {
            let (mut sq, mut sum) = (0i64, 0i64);
            for y in -r..=r {
                for x in -r..=r {
                    let v = get(i as i32 + x - 1, j as i32 + y - 1) as i64;
                    sq += v * v;
                    sum += v;
                }
            }
            let d = round(sum, depth - 8);
            let variance = (round(sq, 2 * (depth - 8)) * n - d * d).max(0);
            let z = round(variance * scale, 20);
            let a = if z == 0 {
                1
            } else if z >= 255 {
                256
            } else {
                (256 * z + z / 2) / (z + 1)
            };
            let b = round((256 - a) * sum * ((4096 + n / 2) / n), 12);
            params[j * pitch + i] = (a as i32, b as i32);
        }
    }
    let mut result = Vec::with_capacity(w * h);
    for j in 0..h {
        let shift = if pass == 0 && j % 2 == 1 { 8 } else { 9 };
        for i in 0..w {
            let mut v = 0;
            let orig = get(i as i32, j as i32);
            for y in 0..3 {
                if pass == 0 && (j + y) % 2 != 0 {
                    continue;
                }
                for x in 0..3 {
                    let wt = if pass == 0 {
                        5 + i32::from(x == 1)
                    } else {
                        3 + i32::from(x == 1 || y == 1)
                    };
                    let (a, b) = params[(j + y) * pitch + i + x];
                    v += wt * (a * orig + b);
                }
            }
            result.push((v + (1 << (shift - 1))) >> shift);
        }
    }
    result
}
