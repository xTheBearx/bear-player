use super::*;
pub(super) type Mv = [i32; 2];
const UPDATE_MV: [[u8; 19]; 2] = [
    [
        237, 246, 253, 253, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 250, 250, 252, 254,
        254,
    ],
    [
        231, 243, 245, 253, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 251, 251, 254, 254,
        254,
    ],
];
const MODES: [[u8; 4]; 6] = [
    [7, 1, 1, 143],
    [14, 18, 14, 107],
    [135, 64, 57, 68],
    [60, 56, 128, 65],
    [159, 134, 128, 34],
    [234, 188, 128, 28],
];
#[derive(Clone)]
pub(super) struct Context {
    pub y: [u8; 4],
    pub uv: [u8; 3],
    mv: [[u8; 19]; 2],
    pub bias: [bool; 4],
    pub choice: [u8; 3],
}
impl Default for Context {
    fn default() -> Self {
        Self {
            y: [112, 86, 140, 37],
            uv: [162, 101, 204],
            mv: [
                [
                    162, 128, 225, 146, 172, 147, 214, 39, 156, 128, 129, 132, 75, 145, 178, 206,
                    239, 254, 254,
                ],
                [
                    164, 128, 204, 170, 119, 235, 140, 230, 228, 128, 130, 130, 74, 148, 180, 203,
                    236, 254, 254,
                ],
            ],
            bias: [false; 4],
            choice: [0; 3],
        }
    }
}
impl Context {
    pub fn header(&mut self, r: &mut Bool) -> Option<()> {
        for p in &mut self.choice {
            *p = r.take(8)? as u8
        }
        for a in [&mut self.y[..], &mut self.uv[..]] {
            if r.flag()? {
                for p in a {
                    *p = r.take(8)? as u8
                }
            }
        }
        for (a, u) in self.mv.iter_mut().zip(UPDATE_MV) {
            for (p, prob) in a.iter_mut().zip(u) {
                if r.bit(prob)? {
                    *p = ((r.take(7)? as u8) * 2).max(1)
                }
            }
        }
        Some(())
    }
    fn delta(&self, r: &mut Bool, mut mv: Mv) -> Option<Mv> {
        for (v, p) in mv.iter_mut().zip(self.mv) {
            let mut mag = 0;
            if r.bit(p[0])? {
                for k in [0, 1, 2, 9, 8, 7, 6, 5, 4] {
                    mag |= (r.bit(p[9 + k])? as i32) << k;
                }
                if mag < 16 || r.bit(p[12])? {
                    mag |= 8
                }
            } else {
                mag = r.tree(
                    &[2, 8, 4, 6, 0, -1, -2, -3, 10, 12, -4, -5, -6, -7],
                    &p[2..],
                )? as i32
            }
            *v += if mag != 0 && r.bit(p[1])? {
                -2 * mag
            } else {
                2 * mag
            };
        }
        Some(mv)
    }
    pub fn modes(
        &self,
        r: &mut Bool,
        mb: &mut Mb,
        before: &[Mb],
        cols: usize,
        rows: usize,
    ) -> Option<()> {
        let idx = before.len();
        let x = idx % cols;
        let y = idx / cols;
        let empty = Mb::default();
        let neighbor = |a: usize, b: usize| {
            if x >= a && y >= b {
                &before[idx - a - b * cols]
            } else {
                &empty
            }
        };
        let top = neighbor(0, 1);
        let left = neighbor(1, 0);
        mb.reference = if !r.bit(self.choice[1])? {
            1
        } else {
            2 + r.bit(self.choice[2])? as usize
        };
        let mut weight = [0; 4];
        let mut cand = [[0; 2]; 4];
        let mut split = 0;
        let mut used = 0;
        for (b, w) in [(top, 2), (left, 2), (neighbor(1, 1), 1)] {
            if b.reference == 0 {
                continue;
            }
            if b.mode == 9 {
                split += w
            }
            let mut mv = b.mv[15];
            if self.bias[b.reference] != self.bias[mb.reference] {
                mv = mv.map(|n| -n)
            }
            if mv == [0; 2] {
                weight[0] += w;
                continue;
            }
            if mv != cand[used] {
                used += 1;
                cand[used] = mv
            }
            weight[used] += w;
        }
        if used == 3 && cand[3] == cand[1] {
            weight[1] += 1
        }
        weight[3] = split;
        if weight[2] > weight[1] {
            weight.swap(1, 2);
            cand.swap(1, 2)
        }
        for mv in &mut cand[1..3] {
            mv[0] = mv[0].clamp(-128 * (y as i32 + 1), 128 * (rows - y) as i32);
            mv[1] = mv[1].clamp(-128 * (x as i32 + 1), 128 * (cols - x) as i32);
        }
        let best = if weight[1] >= weight[0] {
            cand[1]
        } else {
            [0; 2]
        };
        let probs: [u8; 4] = std::array::from_fn(|i| MODES[weight[i]][i]);
        mb.mode = r.tree(&[-5, 2, -6, 4, -7, 6, -8, -9], &probs)?;
        if mb.mode != 9 {
            mb.mv.fill(match mb.mode {
                5 => [0, 0],
                6 => cand[1],
                7 => cand[2],
                _ => self.delta(r, best)?,
            });
            return Some(());
        }
        let (w, h) = if !r.bit(110)? {
            (1, 1)
        } else if !r.bit(111)? {
            (2, 2)
        } else if !r.bit(150)? {
            (4, 2)
        } else {
            (2, 4)
        };
        for j in (0..4).step_by(h) {
            for i in (0..4).step_by(w) {
                let k = j * 4 + i;
                let a = if j == 0 { top.mv[12 + i] } else { mb.mv[k - 4] };
                let l = if i == 0 {
                    left.mv[4 * j + 3]
                } else {
                    mb.mv[k - 1]
                };
                let c = if a == l {
                    if a == [0, 0] { 4 } else { 3 }
                } else if a == [0, 0] {
                    2
                } else if l == [0, 0] {
                    1
                } else {
                    0
                };
                let p = [
                    [147, 136, 18],
                    [106, 145, 1],
                    [179, 121, 1],
                    [223, 1, 34],
                    [208, 1, 1],
                ][c];
                let v = if !r.bit(p[0])? {
                    l
                } else if !r.bit(p[1])? {
                    a
                } else if !r.bit(p[2])? {
                    [0, 0]
                } else {
                    self.delta(r, best)?
                };
                for t in 0..h {
                    mb.mv[k + 4 * t..k + 4 * t + w].fill(v)
                }
            }
        }
        Some(())
    }
}
const FILTER: [[i32; 6]; 8] = [
    [0, 0, 128, 0, 0, 0],
    [0, -6, 123, 12, -1, 0],
    [2, -11, 108, 36, -8, 1],
    [0, -9, 93, 50, -6, 0],
    [3, -16, 77, 77, -16, 3],
    [0, -6, 50, 93, -9, 0],
    [1, -8, 36, 108, -11, 2],
    [0, -1, 12, 123, -6, 0],
];
pub(super) fn inter(
    dst: &mut Plane,
    src: &Plane,
    x: usize,
    y: usize,
    m: &Mb,
    j: usize,
    n: usize,
    version: usize,
) {
    let [dy, dx] = if n == 16 {
        m.mv[j]
    } else {
        let k = j % 2 * 2 + j / 2 * 8;
        std::array::from_fn(|i| {
            let sum = [0, 1, 4, 5]
                .iter()
                .map(|&offset| m.mv[k + offset][i])
                .sum::<i32>();
            let v = (sum + sum.signum() * 4) / 8;
            if version == 3 { v & !7 } else { v }
        })
    };
    let (sx, sy) = (x as i32 + (dx >> 3), y as i32 + (dy >> 3));
    let stride = src.stride;
    let height = src.data.len() / stride;
    let read = |x: i32, y: i32| {
        src.data[y.clamp(0, height as i32 - 1) as usize * stride
            + x.clamp(0, stride as i32 - 1) as usize] as i32
    };
    let taps = |d: i32| {
        if version == 0 {
            FILTER[(d & 7) as usize]
        } else {
            let t = (d & 7) * 16;
            [0, 0, 128 - t, t, 0, 0]
        }
    };
    let h = taps(dx);
    let v = taps(dy);
    for i in 0..4 {
        let mut lines = [0; 9];
        for (a, value) in lines.iter_mut().enumerate() {
            let row = sy + a as i32 - 2;
            *value = if dx & 7 == 0 {
                read(sx + i, row)
            } else {
                predict::clip(
                    (64 + h
                        .iter()
                        .enumerate()
                        .map(|(k, &c)| c * read(sx + i + k as i32 - 2, row))
                        .sum::<i32>())
                        >> 7,
                ) as i32
            };
        }
        for b in 0..4 {
            let z = if dy & 7 == 0 {
                lines[b + 2]
            } else {
                (64 + v.iter().zip(&lines[b..]).map(|(c, s)| c * s).sum::<i32>()) >> 7
            };
            dst.data[(y + b) * stride + x + i as usize] = predict::clip(z)
        }
    }
}
