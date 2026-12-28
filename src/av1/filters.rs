//! AV1 sections 7.14 and 7.15 for frames without segmentation.
use crate::bits::Bits;

// Reference and mode adjustments persist through the primary reference
// even on pictures where application of the adjustments is disabled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Deltas([i32; 10]);
impl Default for Deltas {
    fn default() -> Self {
        Self([1, 0, 0, 0, -1, 0, -1, -1, 0, 0])
    }
}
impl Deltas {
    fn adjust(self, base: i32, mask: u8, global: bool) -> i32 {
        let delta = if mask == 0 {
            self.0[0]
        } else {
            self.0[1 + mask.trailing_zeros() as usize] + self.0[8 + usize::from(!global)]
        };
        (base + (delta << (base >> 5))).clamp(0, 63)
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct Filters {
    pub restore: super::restoration::Header,
    level: [i32; 4],
    sharp: i32,
    deltas: bool,
    pub saved: Deltas,
    strength: [[i32; 2]; 8],
    bits: usize,
    damping: usize,
}

impl Filters {
    pub fn read(b: &mut Bits<'_>, cdef: bool, saved: Deltas) -> Option<Self> {
        let mut f = Self {
            saved,
            ..Self::default()
        };
        for level in &mut f.level[..2] {
            *level = b.get(6)? as i32;
        }
        if f.level[..2] != [0, 0] {
            for level in &mut f.level[2..] {
                *level = b.get(6)? as i32;
            }
        }
        f.sharp = b.get(3)? as i32;
        f.deltas = b.flag()?;
        if f.deltas && b.flag()? {
            for v in &mut f.saved.0 {
                if b.flag()? {
                    *v = ((b.get(7)? as i32) ^ 64) - 64;
                }
            }
        }
        if cdef {
            f.damping = 3 + b.get(2)?;
            f.bits = b.get(2)?;
            for strength in &mut f.strength[..1 << f.bits] {
                *strength = [b.get(6)? as i32, b.get(6)? as i32];
            }
        }
        Some(f)
    }
    pub fn active(self) -> bool {
        self.restore.active() || self.level != [0; 4] || self.strength != [[0; 2]; 8]
    }

    // Read once at the first non-skipped block in each 64x64 filter unit.
    pub fn select(&self, s: &mut super::Symbols, slot: &mut Option<usize>) -> Option<()> {
        if slot.is_none() {
            let mut value = 0;
            for _ in 0..self.bits {
                value = value * 2 + s.read(&mut [16384, 32768, 0])?;
            }
            *slot = Some(value);
        }
        Some(())
    }
    pub fn apply(
        self,
        img: &mut [u16],
        w: usize,
        h: usize,
        depth: usize,
        blocks: &[(usize, usize, usize, usize, usize)],
        coded: &[bool],
        indices: &[Option<usize>],
        levels: &[[i8; 4]],
        refs: &[u8],
        global: &[bool],
        restore: &super::restoration::Grid,
    ) {
        let shift = depth - 8;
        let mut sizes = vec![[0u8; 2]; w * h / 16 + w * h / 64];
        let addr = |p: usize, x: usize, y: usize| {
            if p == 0 {
                y / 4 * (w / 4) + x / 4
            } else {
                w * h / 16 + y / 4 * (w / 8) + x / 4
            }
        };
        for &(p, x, y, bw, bh) in blocks {
            if p == 2 {
                continue;
            }
            for j in (y..(y + bh).min(h >> p)).step_by(4) {
                for i in (x..(x + bw).min(w >> p)).step_by(4) {
                    sizes[addr(p, i, j)] = [bw as u8, bh as u8];
                }
            }
        }
        for pass in 0..2 {
            for &(p, x, y, bw, bh) in blocks {
                let kind = if p == 0 { pass } else { p + 1 };
                let base_level = self.level[kind];
                if (base_level == 0 && !(p == 0 && self.level[..2] != [0, 0])) || [x, y][pass] == 0
                {
                    continue;
                }
                let sub = usize::from(p != 0);
                let stride = w >> sub;
                let base = [0, w * h, w * h * 5 / 4][p] + y * stride + x;
                let n = if pass == 0 {
                    bh.min((h >> sub) - y)
                } else {
                    bw.min(stride - x)
                };
                let step = [1, stride];
                for i in 0..n {
                    let get_level = |u: usize, v: usize| {
                        let unit = ((v << sub) / 64) * w.div_ceil(64) + (u << sub) / 64;
                        let base_level = (base_level + levels[unit][kind] as i32).clamp(0, 63);
                        if !self.deltas {
                            return base_level;
                        }
                        let col = ((u / 4) << sub) + sub;
                        let row = ((v / 4) << sub) + sub;
                        let index = row * (w / 4) + col;
                        if refs.is_empty() {
                            self.saved.adjust(base_level, 0, false)
                        } else {
                            self.saved.adjust(base_level, refs[index], global[index])
                        }
                    };
                    let (u, v) = if pass == 0 { (x, y + i) } else { (x + i, y) };
                    let mut l = get_level(u, v);
                    if l == 0 {
                        l = if pass == 0 {
                            get_level(u - 1, v)
                        } else {
                            get_level(u, v - 1)
                        };
                        if l == 0 {
                            continue;
                        }
                    }
                    let lim = if self.sharp == 0 {
                        l
                    } else {
                        (l >> (1 + i32::from(self.sharp > 4))).clamp(1, 9 - self.sharp)
                    };
                    edge(
                        img,
                        base + i * step[1 - pass],
                        step[pass],
                        p == 0,
                        {
                            let (u, v) = if pass == 0 {
                                (x - 1, y + i)
                            } else {
                                (x + i, y - 1)
                            };
                            [bw, bh][pass].min(sizes[addr(p, u, v)][pass] as usize)
                        },
                        shift,
                        [lim, 2 * (l + 2) + lim, l >> 4],
                    );
                }
            }
        }
        if coded.is_empty() || self.strength == [[0; 2]; 8] {
            if self.restore.active() {
                restore.apply(img, &[], w, h, depth);
            }
            return;
        }
        let src = img.to_vec();
        for y in (0..h).step_by(8) {
            for x in (0..w).step_by(8) {
                if !coded[y / 8 * w.div_ceil(8) + x / 8] {
                    continue;
                }
                let (dir, var) = direction(&src[y * w + x..], w, shift);
                for p in 0..3 {
                    let sub = usize::from(p != 0);
                    let s =
                        self.strength[indices[y / 64 * w.div_ceil(64) + x / 64].unwrap_or(0)][sub];
                    if s == 0 {
                        continue;
                    }
                    let mut pri = (s >> 2) << shift;
                    let sec = [0, 1, 2, 4][(s & 3) as usize] << shift;
                    let d = if pri == 0 { 0 } else { dir };
                    if p == 0 {
                        let factor = (var >> 6).max(1).ilog2().min(12) as i32;
                        pri = if var == 0 {
                            0
                        } else {
                            (pri * (4 + factor) + 8) >> 4
                        };
                    }
                    let damping = self.damping + shift - sub;
                    let base = [0, w * h, w * h * 5 / 4][p];
                    let stride = w >> sub;
                    let tap = if (pri >> shift) & 1 == 0 {
                        [4, 2]
                    } else {
                        [3, 3]
                    };
                    for r in (y >> sub)..((y + 8) >> sub) {
                        for c in (x >> sub)..((x + 8) >> sub) {
                            let i = base + r * stride + c;
                            let v = src[i] as i32;
                            let (mut lo, mut hi, mut sum) = (v, v, 0);
                            for (a, limit, taps) in [
                                (d, pri, tap),
                                ((d + 2) % 8, sec, [2, 1]),
                                ((d + 6) % 8, sec, [2, 1]),
                            ] {
                                for (k, (dy, dx)) in DIR[a].iter().copied().enumerate() {
                                    for sign in [-1, 1] {
                                        let u = c.wrapping_add_signed(dx * sign);
                                        let t = r.wrapping_add_signed(dy * sign);
                                        if u >= stride || t >= h >> sub {
                                            continue;
                                        }
                                        let near = src[base + t * stride + u] as i32;
                                        lo = lo.min(near);
                                        hi = hi.max(near);
                                        if limit > 0 {
                                            let diff = near - v;
                                            let adj =
                                                damping.saturating_sub(limit.ilog2() as usize);
                                            sum += taps[k]
                                                * diff.signum()
                                                * (limit - (diff.abs() >> adj))
                                                    .clamp(0, diff.abs());
                                        }
                                    }
                                }
                            }
                            img[i] =
                                (v + ((8 + sum - i32::from(sum < 0)) >> 4)).clamp(lo, hi) as u16;
                        }
                    }
                }
            }
        }
        restore.apply(img, &src, w, h, depth);
    }
}
const DIR: [[(isize, isize); 2]; 8] = [
    [(-1, 1), (-2, 2)],
    [(0, 1), (-1, 2)],
    [(0, 1), (0, 2)],
    [(0, 1), (1, 2)],
    [(1, 1), (2, 2)],
    [(1, 0), (2, 1)],
    [(1, 0), (2, 0)],
    [(1, 0), (2, -1)],
];

fn direction(src: &[u16], stride: usize, shift: usize) -> (usize, i32) {
    let mut lines = [[(0i32, 0i32); 15]; 8];
    for i in 0..8 {
        for j in 0..8 {
            let v = (src[i * stride + j] as i32 >> shift) - 128;
            for (d, k) in [
                i + j,
                i + j / 2,
                i,
                3 + i - j / 2,
                7 + i - j,
                3 + j - i / 2,
                j,
                j + i / 2,
            ]
            .into_iter()
            .enumerate()
            {
                lines[d][k].0 += v;
                lines[d][k].1 += 1;
            }
        }
    }
    let cost = lines.map(|line| {
        line.into_iter()
            .map(|(s, n)| s * s * (840 / n.max(1)))
            .sum::<i32>()
    });
    let d = (0..8).min_by_key(|&i| -cost[i]).unwrap();
    (d, (cost[d] - cost[(d + 4) % 8]) >> 10)
}

// Only the smaller adjacent transform can determine the tap span.
fn edge(
    img: &mut [u16],
    i: usize,
    step: usize,
    y: bool,
    size: usize,
    shift: usize,
    params: [i32; 3],
) {
    let [limit, blimit, thresh] = params.map(|v| v << shift);
    let idx = |j: isize| i.wrapping_add_signed(j * step as isize);
    let get = |j| img[idx(j)] as i32;
    if 2 * (get(-1) - get(0)).abs() + (get(-2) - get(1)).abs() / 2 > blimit {
        return;
    }
    let len = if size < 8 {
        1
    } else if y {
        3
    } else {
        2
    };
    let delta = |a, b| {
        (get(a) - get(b))
            .abs()
            .max((get(-1 - a) - get(-1 - b)).abs())
    };
    if (1..=len).any(|k| delta(k, k - 1) > limit) {
        return;
    }
    if size >= 8 && (1..=len).all(|k| delta(k, 0) <= 1 << shift) {
        let n = if y && size >= 16 && (4..=6).all(|k| delta(k, 0) <= 1 << shift) {
            6
        } else {
            len
        };
        let bits = if n == 6 { 4 } else { 3 };
        let mut result = [0u16; 12];
        for k in -n..n {
            let mut sum = 1 << (bits - 1);
            for j in -n..=n {
                let weight = 1 + i32::from(j.abs() <= isize::from(n != 3));
                sum += weight * get((k + j).clamp(-n - 1, n));
            }
            result[(k + n) as usize] = (sum >> bits) as u16;
        }
        for k in -n..n {
            img[idx(k)] = result[(k + n) as usize]
        }
    } else {
        let hev = delta(1, 0) > thresh;
        let mid = 128 << shift;
        let clip = |v: i32| v.clamp(-mid, mid - 1);
        let f = clip(3 * (get(0) - get(-1)) + if hev { clip(get(-2) - get(1)) } else { 0 });
        let a = clip(f + 4) >> 3;
        let b = clip(f + 3) >> 3;
        let c = if hev { 0 } else { (a + 1) >> 1 };
        for (k, v) in [c, b, -a, -c].into_iter().enumerate() {
            let pos = idx(k as isize - 2);
            img[pos] = (img[pos] as i32 + v).clamp(0, 2 * mid - 1) as u16;
        }
    }
}

#[cfg(test)]
mod delta_tests {
    use super::*;
    #[test]
    fn selective_updates_inherit_and_scale() {
        // Two luma levels, chroma levels, sharpness, enable and update.
        let bits = "10000001111100001000000100011".to_owned()
            + "1"
            + "1111110"
            + "0"
            + "0"
            + "0"
            + "0"
            + "0"
            + "0"
            + "0"
            + "1"
            + "0000011"
            + "1"
            + "1000000";
        let mut buf = [0u8; 8];
        for (i, v) in bits.bytes().enumerate() {
            buf[i / 8] |= (v - b'0') << (7 - i % 8);
        }
        let mut b = Bits::new(&buf);
        let f = Filters::read(&mut b, false, Deltas::default()).unwrap();
        assert_eq!(b.pos, bits.len());
        assert_eq!(f.saved.adjust(32, 0, false), 28);
        assert_eq!(f.saved.adjust(31, 8, true), 33);
        assert_eq!(f.saved.adjust(32, 1, false), 0);
        assert_eq!(f.saved.adjust(62, 1, true), 63);
        let inactive = Filters::read(&mut Bits::new(&[0, 0]), false, f.saved).unwrap();
        assert!(!inactive.deltas);
        let inherited = Filters::read(&mut Bits::new(&[0, 1, 0]), false, inactive.saved).unwrap();
        assert!(inherited.deltas);
        assert_eq!(inherited.saved, f.saved);
        assert!(Filters::read(&mut Bits::new(&buf[..6]), false, Deltas::default()).is_none());
    }
}
