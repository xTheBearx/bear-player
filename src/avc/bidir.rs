// Spatial and temporal direct and list prediction for progressive B slices.
use super::{Bits, Decoder, Plane, cabac};
pub type Vector = Option<(usize, [i32; 2])>;
pub struct Motion {
    pub v: [Vec<Vector>; 2],
    diff: [Vec<[i32; 2]>; 2],
    direct: Vec<bool>,
    pub lists: [Vec<usize>; 2],
    pub active: [usize; 2],
    pub mbaff: bool,
    pub start: usize,
    stride: usize,
    poc: i32,
}
struct Part {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    group: usize,
    mask: usize,
}
impl Motion {
    pub fn new(d: &Decoder, poc: i32, active: [usize; 2]) -> Self {
        let n = d.w * d.h / 16;
        let mut lists: [Vec<usize>; 2] = std::array::from_fn(|_| (0..d.orders.len()).collect());
        lists[0].sort_by_key(|&i| {
            let x = d.orders[i] - poc;
            (x >= 0, x.abs())
        });
        lists[1].sort_by_key(|&i| {
            let x = d.orders[i] - poc;
            (x <= 0, x.abs())
        });
        if lists[0] == lists[1] && lists[1].len() > 1 {
            lists[1].swap(0, 1)
        }
        Self {
            v: std::array::from_fn(|_| vec![None; n]),
            diff: std::array::from_fn(|_| vec![[0; 2]; n]),
            direct: vec![false; n],
            lists,
            active,
            mbaff: false,
            start: 0,
            stride: d.w / 4,
            poc,
        }
    }
    fn available(&self, pos: usize) -> bool {
        pos / self.stride / 4 * (self.stride / 4) + (pos % self.stride) / 4 >= self.start
    }
    fn pred(&self, list: usize, pos: usize, w: usize, h: usize, refid: Option<usize>) -> Vector {
        let stride = self.stride;
        let gx = pos % stride;
        let gy = pos / stride;
        let grid = &self.v[list];
        let a = if gx > 0 && self.available(pos - 1) {
            grid[pos - 1]
        } else {
            None
        };
        let b = if gy > 0 && self.available(pos - stride) {
            grid[pos - stride]
        } else {
            None
        };
        let c = if gy == 0 {
            None
        } else if gx + w < stride
            && self.available(pos - stride + w)
            && !(self.mbaff && gy % 8 == 4 && gx % 4 + w >= 4)
            && (gy % 4 == 0 || gx % 4 + w < 4 && !(gx % 4 == 1 && gy % 4 == 2 && w == 1))
        {
            grid[pos - stride + w]
        } else if gx > 0 && self.available(pos - stride - 1) {
            grid[pos - stride - 1]
        } else {
            None
        };
        let id = refid.or_else(|| [a, b, c].into_iter().flatten().map(|v| v.0).min())?;
        let primary = if w == 4 && h == 2 {
            if gy % 4 == 0 { b } else { a }
        } else if w == 2 && h == 4 {
            if gx % 4 == 0 { a } else { c }
        } else {
            None
        };
        let mut matching = [a, b, c].into_iter().flatten().filter(|v| v.0 == id);
        if let Some(v) = primary.filter(|v| v.0 == id) {
            return Some(v);
        }
        if (gy == 0 || !self.available(pos - stride)) && c.is_none() {
            return Some((id, a.unwrap_or_default().1));
        }
        if let Some(v) = matching.next() {
            if matching.next().is_none() {
                return Some(v);
            }
        }
        Some((
            id,
            std::array::from_fn(|j| {
                let mut v = [a, b, c].map(|m| m.unwrap_or_default().1[j]);
                v.sort();
                v[1]
            }),
        ))
    }
    fn fill(&mut self, list: usize, pos: usize, w: usize, h: usize, m: Vector, diff: [i32; 2]) {
        for i in 0..h {
            let start = pos + i * self.stride;
            self.v[list][start..start + w].fill(m);
            self.diff[list][start..start + w].fill(diff)
        }
    }
    pub fn decode(
        &mut self,
        d: &Decoder,
        planes: &mut [Plane; 3],
        r: &mut Bits,
        cab: &mut Option<cabac::Reader>,
        code: usize,
        mx: usize,
        my: usize,
    ) -> Option<bool> {
        let mut parts = vec![];
        match code {
            0..=3 => parts.push(Part {
                x: 0,
                y: 0,
                w: 4,
                h: 4,
                group: 0,
                mask: code,
            }),
            4..=21 => {
                let pair = [
                    [1, 1],
                    [2, 2],
                    [1, 2],
                    [2, 1],
                    [1, 3],
                    [2, 3],
                    [3, 1],
                    [3, 2],
                    [3, 3],
                ][(code - 4) / 2];
                let (w, h) = if code % 2 == 0 { (4, 2) } else { (2, 4) };
                for i in 0..2 {
                    parts.push(Part {
                        x: i * w % 4,
                        y: i * h % 4,
                        w,
                        h,
                        group: i,
                        mask: pair[i],
                    })
                }
            }
            22 => {
                for i in 0..4 {
                    let sub = if let Some(c) = cab {
                        if c.bin(36)? == 0 {
                            0
                        } else if c.bin(37)? == 0 {
                            1 + c.bin(39)?
                        } else if c.bin(38)? == 0 {
                            3 + 2 * c.bin(39)? + c.bin(39)?
                        } else if c.bin(39)? == 0 {
                            7 + 2 * c.bin(39)? + c.bin(39)?
                        } else {
                            11 + c.bin(39)?
                        }
                    } else {
                        r.ue()?
                    };
                    let mask = *[0, 1, 2, 3, 1, 1, 2, 2, 3, 3, 1, 2, 3].get(sub)?;
                    let (w, h) = match sub {
                        0..=3 => (2, 2),
                        4 | 6 | 8 => (2, 1),
                        5 | 7 | 9 => (1, 2),
                        _ => (1, 1),
                    };
                    for y in (0..2).step_by(h) {
                        for x in (0..2).step_by(w) {
                            parts.push(Part {
                                x: i % 2 * 2 + x,
                                y: i / 2 * 2 + y,
                                w,
                                h,
                                group: i,
                                mask,
                            })
                        }
                    }
                }
            }
            _ => return None,
        }
        let base = my * 4 * self.stride + mx * 4;
        let mut direct = [
            self.pred(0, base, 4, 4, None),
            self.pred(1, base, 4, 4, None),
        ];
        if direct == [None, None] {
            direct = [Some((0, [0; 2])); 2]
        }
        for t in parts.iter().filter(|p| p.mask == 0) {
            for y in (t.y..t.y + t.h).step_by(2) {
                for x in (t.x..t.x + t.w).step_by(2) {
                    let pos = base + y * self.stride + x;
                    let col = base + (y / 2 * 3) * self.stride + x / 2 * 3;
                    let future = *self.lists[1].first()?;
                    let zero = !d.temporal && *d.near_zero.get(future)?.get(col)?;
                    if d.temporal {
                        direct = [Some((0, [0; 2])); 2];
                        if let Some((poc, mv)) = *d.colocated.get(future)?.get(col)? {
                            let id = self.lists[0].iter().position(|&i| d.orders[i] == poc)?;
                            let td = (d.orders[future] - poc).clamp(-128, 127);
                            let tb = (self.poc - poc).clamp(-128, 127);
                            let factor = if td == 0 {
                                256
                            } else {
                                ((tb * ((16384 + (td / 2).abs()) / td) + 32) >> 6)
                                    .clamp(-1024, 1023)
                            };
                            let forward = mv.map(|v| (factor * v + 128) >> 8);
                            direct = [
                                Some((id, forward)),
                                Some((0, std::array::from_fn(|i| forward[i] - mv[i]))),
                            ];
                        }
                    }
                    for l in 0..2 {
                        let mut m = direct[l];
                        if zero && m.is_some_and(|v| v.0 == 0) {
                            m = Some((0, [0, 0]))
                        }
                        self.fill(l, pos, 2, 2, m, [0; 2]);
                    }
                    for j in 0..2 {
                        for i in 0..2 {
                            self.direct[pos + j * self.stride + i] = true
                        }
                    }
                }
            }
        }
        for l in 0..2 {
            let mut ids = [None; 4];
            for t in parts.iter().filter(|t| t.mask & (1 << l) != 0) {
                let pos = base + t.y * self.stride + t.x;
                if ids[t.group].is_none() {
                    let nz = |k: usize| !self.direct[k] && self.v[l][k].is_some_and(|v| v.0 > 0);
                    let ctx = usize::from(
                        pos % self.stride > 0 && self.available(pos - 1) && nz(pos - 1),
                    ) + 2 * usize::from(
                        pos >= self.stride
                            && self.available(pos - self.stride)
                            && nz(pos - self.stride),
                    );
                    let n = self.active[l];
                    let id = if n == 1 {
                        0
                    } else if let Some(c) = cab {
                        c.ref_id(ctx)?
                    } else if n == 2 {
                        1 - r.get(1)?
                    } else {
                        r.ue()?
                    };
                    if id >= n {
                        return None;
                    }
                    ids[t.group] = Some(id)
                }
                self.fill(l, pos, t.w, t.h, Some((ids[t.group]?, [0; 2])), [0; 2])
            }
        }
        for l in 0..2 {
            for t in parts.iter().filter(|t| t.mask & (1 << l) != 0) {
                let pos = base + t.y * self.stride + t.x;
                let id = self.v[l][pos]?.0;
                let mut v = self.pred(l, pos, t.w, t.h, Some(id))?.1;
                let mut delta = [0; 2];
                for axis in 0..2 {
                    let a = if pos % self.stride > 0 && self.available(pos - 1) {
                        self.diff[l][pos - 1][axis]
                    } else {
                        0
                    };
                    let b = if pos >= self.stride && self.available(pos - self.stride) {
                        self.diff[l][pos - self.stride][axis]
                    } else {
                        0
                    };
                    let dv = if let Some(c) = cab {
                        c.mvd(axis, a + b)?
                    } else {
                        r.se()?
                    };
                    v[axis] += dv;
                    if v[axis].abs() > 32768 {
                        return None;
                    }
                    delta[axis] = dv.abs()
                }
                self.fill(l, pos, t.w, t.h, Some((id, v)), delta)
            }
        }
        for y in 0..4 {
            for x in 0..4 {
                let pos = base + y * self.stride + x;
                let mut first: Option<usize> = None;
                for l in 0..2 {
                    let Some((id, mv)) = self.v[l][pos] else {
                        continue;
                    };
                    let k = *self.lists[l].get(id)?;
                    let prev = d.refs.get(k)?;
                    let mut weight = 32;
                    if let Some(a) = first {
                        if d.wb == 2 {
                            let td = (d.orders[k] - d.orders[a]).clamp(-128, 127);
                            let tb = (self.poc - d.orders[a]).clamp(-128, 127);
                            if td != 0 {
                                let w = ((tb * ((16384 + (td / 2).abs()) / td) + 32) >> 8)
                                    .clamp(-64, 128);
                                if (-64..128).contains(&w) {
                                    weight = w
                                }
                            }
                        }
                    }
                    for j in 0..3 {
                        let n = if j == 0 { 4 } else { 2 };
                        let (u, v) = ((mx * 4 + x) * n, (my * 4 + y) * n);
                        let pl = &mut planes[j];
                        let mut old = [0; 16];
                        if first.is_some() {
                            for i in 0..n * n {
                                old[i] = pl.data[(v + i / n) * pl.w + u + i % n] as i32
                            }
                        }
                        pl.motion(&prev[j], u, v, n, n, j != 0, mv, None);
                        if first.is_some() {
                            for i in 0..n * n {
                                let p = &mut pl.data[(v + i / n) * pl.w + u + i % n];
                                *p = (((64 - weight) * old[i] + weight * (*p as i32) + 32) >> 6)
                                    .clamp(0, pl.max) as u16
                            }
                        }
                    }
                    first = Some(k)
                }
            }
        }
        Some(parts.iter().all(|t| t.w >= 2 && t.h >= 2))
    }
}
