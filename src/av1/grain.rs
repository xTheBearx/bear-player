//! AV1 7.18.3. Apply film grain to display samples only, never to references.
use super::{Bits, gaussian::GAUSSIAN};
#[derive(Clone, Default)]
pub(super) struct Grain {
    seed: usize,
    scales: [Vec<i32>; 3],
    from_y: bool,
    scaling: usize,
    lag: usize,
    coeff: [Vec<i32>; 3],
    ar_shift: usize,
    shift: usize,
    mix: [[i32; 3]; 3],
    overlap: bool,
    limited: bool,
}
fn random(seed: &mut usize, bits: usize) -> usize {
    let v = *seed;
    let feedback = (v ^ (v >> 1) ^ (v >> 3) ^ (v >> 12)) & 1;
    *seed = (v >> 1) | (feedback << 15);
    *seed >> (16 - bits)
}
fn round(v: i32, n: usize) -> i32 {
    if n == 0 { v } else { (v + (1 << (n - 1))) >> n }
}
fn curve(b: &mut Bits, limit: usize) -> Option<Vec<i32>> {
    let n = b.get(4)?;
    if n > limit {
        return None;
    }
    let mut result = Vec::new();
    let mut last = None;
    for _ in 0..n {
        let x = b.get(8)?;
        let y = b.get(8)? as i32;
        if let Some((start, base)) = last {
            if x <= start {
                return None;
            }
            let span = (x - start) as i32;
            let slope = (y - base) * ((65536 + span / 2) / span);
            for i in 0..span {
                result.push(base + round(i * slope, 16))
            }
        } else {
            result.resize(x, y)
        }
        last = Some((x, y));
    }
    if let Some((_, y)) = last {
        result.resize(256, y)
    }
    Some(result)
}
impl Grain {
    pub fn read(
        b: &mut Bits,
        present: bool,
        refs: Option<(&[Grain; 8], &[usize; 7])>,
    ) -> Option<Self> {
        if !present || !b.flag()? {
            return Some(Self::default());
        }
        let seed = b.get(16)?;
        if let Some((saved, indices)) = refs {
            if !b.flag()? {
                let i = b.get(3)?;
                if !indices.contains(&i) {
                    return None;
                }
                return Some(Self {
                    seed,
                    ..saved[i].clone()
                });
            }
        }
        let mut g = Self {
            seed,
            ..Default::default()
        };
        g.scales[0] = curve(b, 14)?;
        g.from_y = b.flag()?;
        if !g.scales[0].is_empty() && !g.from_y {
            for p in 1..3 {
                g.scales[p] = curve(b, 10)?
            }
        }
        g.scaling = b.get(2)? + 8;
        g.lag = b.get(2)?;
        let count = 2 * g.lag * (g.lag + 1);
        for p in 0..3 {
            if !g.scales[p].is_empty() || p > 0 && g.from_y {
                for _ in 0..count + usize::from(p > 0 && !g.scales[0].is_empty()) {
                    g.coeff[p].push(b.get(8)? as i32 - 128);
                }
            }
        }
        g.ar_shift = b.get(2)? + 6;
        g.shift = b.get(2)?;
        for p in 1..3 {
            if !g.scales[p].is_empty() {
                g.mix[p] = [
                    b.get(8)? as i32 - 128,
                    b.get(8)? as i32 - 128,
                    b.get(9)? as i32 - 256,
                ];
            }
        }
        g.overlap = b.flag()?;
        g.limited = b.flag()?;
        Some(g)
    }
    fn noise(&self, p: usize, depth: usize, luma: &[i32]) -> Vec<i32> {
        let mut seed = self.seed ^ [0, 0xb524, 0x49d8][p];
        let (w, h) = if p == 0 { (82, 73) } else { (44, 38) };
        let mut buf: Vec<_> = (0..w * h)
            .map(|_| {
                round(
                    GAUSSIAN[random(&mut seed, 11)] as i32,
                    12 - depth + self.shift,
                )
            })
            .collect();
        let mid = 1 << (depth - 1);
        let lag = self.lag;
        for y in 3..h {
            for x in 3..w - 3 {
                let k = y * w + x;
                let mut sum = 0;
                let mut cs = self.coeff[p].iter();
                for row in y - lag..=y {
                    let end = if row == y { x } else { x + lag + 1 };
                    for col in x - lag..end {
                        sum += buf[row * w + col] * cs.next().unwrap();
                    }
                }
                if let Some(c) = cs.next() {
                    let j = (2 * y - 3) * 82 + 2 * x - 3;
                    sum += c * round(luma[j] + luma[j + 1] + luma[j + 82] + luma[j + 83], 2);
                }
                buf[k] = (buf[k] + round(sum, self.ar_shift)).clamp(-mid, mid - 1);
            }
        }
        buf
    }
    pub fn apply(&self, out: &mut [u16], width: usize, height: usize, depth: usize) {
        if self.scales[0].is_empty() {
            return;
        }
        let luma = self.noise(0, depth, &[]);
        let shift = depth - 8;
        let max = (1 << depth) - 1;
        let mid = 1 << (depth - 1);
        // Chroma scaling reads clean luma. Finish both chroma planes first.
        for p in [1, 2, 0] {
            let table = &self.scales[if self.from_y { 0 } else { p }];
            if table.is_empty() {
                continue;
            }
            let noise;
            let pattern = if p == 0 {
                &luma
            } else {
                noise = self.noise(p, depth, &luma);
                &noise
            };
            let stride = if p == 0 { 82 } else { 44 };
            let sub = usize::from(p > 0);
            let w = (width + sub) >> sub;
            let h = (height + sub) >> sub;
            let offset = [0, width * height, width * height + w * h][p];
            let (minval, maxval) = if self.limited {
                (16 << shift, (if p == 0 { 235 } else { 240 }) << shift)
            } else {
                (0, max)
            };
            let block = 32 >> sub;
            let extra = 2 >> sub;
            let blend = |a: i32, b: i32, i: usize| {
                let (left, right) = if sub == 1 {
                    (23, 22)
                } else if i == 0 {
                    (27, 17)
                } else {
                    (17, 27)
                };
                round(left * a + right * b, 5).clamp(-mid, mid - 1)
            };
            let mut stripe = vec![0; (block + extra) * w];
            let mut prev = vec![0; extra * w];
            for (row, by) in (0..h).step_by(block).enumerate() {
                let mut seed =
                    self.seed ^ (((row * 37 + 178) & 255) << 8) ^ ((row * 173 + 105) & 255);
                for bx in (0..w).step_by(block) {
                    let v = random(&mut seed, 8);
                    let start = |a: usize| if p == 0 { 9 + 2 * a } else { 6 + a };
                    let pos = start(v & 15) * stride + start(v >> 4);
                    for i in 0..block + extra {
                        for j in 0..(block + extra).min(w - bx) {
                            let k = i * w + bx + j;
                            let g = pattern[pos + i * stride + j];
                            stripe[k] = if self.overlap && bx > 0 && j < extra {
                                blend(stripe[k], g, j)
                            } else {
                                g
                            };
                        }
                    }
                }
                for i in 0..block.min(h - by) {
                    for x in 0..w {
                        let k = i * w + x;
                        let g = if self.overlap && row > 0 && i < extra {
                            blend(prev[k], stripe[k], i)
                        } else {
                            stripe[k]
                        };
                        let dst = offset + by * w + k;
                        let orig = out[dst] as i32;
                        let idx = if p == 0 {
                            orig
                        } else {
                            let a = 2 * ((by + i) * width + x);
                            let y = round(
                                out[a] as i32 + out[a + usize::from(2 * x + 1 < width)] as i32,
                                1,
                            );
                            let [m, n, c] = self.mix[p];
                            if self.from_y {
                                y
                            } else {
                                (((orig * m + y * n) >> 6) + (c << shift)).clamp(0, max)
                            }
                        } as usize;
                        let bin = idx >> shift;
                        let mut scale = table[bin];
                        if shift != 0 && bin < 255 {
                            scale += round(
                                (table[bin + 1] - scale) * (idx - (bin << shift)) as i32,
                                shift,
                            )
                        }
                        out[dst] =
                            (orig + round(scale * g, self.scaling)).clamp(minval, maxval) as u16;
                    }
                }
                prev.copy_from_slice(&stripe[block * w..]);
            }
        }
    }
}
