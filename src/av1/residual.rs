use super::{Symbols, tables::*};
const SCAN: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
#[derive(Clone)]
pub(super) struct Residual {
    skip: [[usize; 3]; 13],
    pt: [[usize; 6]; 4],
    extra: [[usize; 3]; 18],
    last: [[usize; 4]; 8],
    base: [[usize; 5]; 84],
    br: [[usize; 5]; 42],
    sign: [[usize; 3]; 6],
}
impl Default for Residual {
    fn default() -> Self {
        Self {
            skip: SKIP,
            pt: PT,
            extra: EXTRA,
            last: LAST,
            base: BASE,
            br: BR,
            sign: [125, 102, 147, 119, 101, 135].map(|x| [128 * x, 32768, 0]),
        }
    }
}
fn bit(s: &mut Symbols) -> Option<usize> {
    s.read(&mut [16384, 32768, 0])
}
fn walsh([mut a, mut c, mut d, mut b]: [i32; 4]) -> [i32; 4] {
    a += c;
    d -= b;
    let mid = (a - d) >> 1;
    b = mid - b;
    c = mid - c;
    [a - b, b, c, d + c]
}
fn inverse(q: [i32; 16]) -> [i32; 16] {
    let mut out = [0; 16];
    for y in 0..4 {
        out[4 * y..4 * y + 4].copy_from_slice(&walsh(std::array::from_fn(|x| q[4 * y + x])))
    }
    for x in 0..4 {
        let col = walsh(std::array::from_fn(|y| out[4 * y + x]));
        for y in 0..4 {
            out[4 * y + x] = col[y]
        }
    }
    out
}
#[derive(Clone, Copy, Default)]
pub(super) struct Edge {
    level: usize,
    sign: i32,
}
impl Residual {
    pub fn reset_counts(&mut self) {
        fn clear<const N: usize>(rows: &mut [[usize; N]]) {
            for row in rows {
                row[N - 1] = 0;
            }
        }
        clear(&mut self.skip);
        clear(&mut self.pt);
        clear(&mut self.extra);
        clear(&mut self.last);
        clear(&mut self.base);
        clear(&mut self.br);
        clear(&mut self.sign);
    }
    pub fn block(
        &mut self,
        s: &mut Symbols,
        p: usize,
        single: bool,
        top: &mut Edge,
        left: &mut Edge,
    ) -> Option<[i32; 16]> {
        let a = top.level.min(left.level);
        let b = top.level.max(left.level);
        let ctx = if p != 0 {
            (if single { 7 } else { 10 }) + (a != 0) as usize + (b != 0) as usize
        } else if single {
            0
        } else if b == 0 {
            1
        } else if a == 0 {
            2 + (b > 3) as usize
        } else {
            4 + (b > 3) as usize + (a > 3) as usize
        };
        if s.read(&mut self.skip[ctx])? != 0 {
            *top = Edge::default();
            *left = *top;
            return Some([0; 16]);
        }
        let tag = s.read(&mut self.pt[2 * p])?;
        let n = if tag < 2 {
            tag + 1
        } else {
            let mut val = 2 + s.read(&mut self.extra[p * 9 + tag - 2])?;
            for _ in 2..tag {
                val = val * 2 + bit(s)?
            }
            val + 1
        };
        let mut q = [0usize; 16];
        for c in (0..n).rev() {
            let pos = SCAN[c];
            let y = pos / 4;
            let x = pos % 4;
            let at = |dy, dx| {
                if y + dy < 4 && x + dx < 4 {
                    q[(y + dy) * 4 + x + dx]
                } else {
                    0usize
                }
            };
            let neighbors = [at(0, 1), at(1, 0), at(1, 1)];
            let mut v = if c == n - 1 {
                let k = match c {
                    0 => 0,
                    1..=2 => 1,
                    3..=4 => 2,
                    _ => 3,
                };
                1 + s.read(&mut self.last[4 * p + k])?
            } else {
                let sum = neighbors
                    .into_iter()
                    .chain([at(0, 2), at(2, 0)])
                    .map(|x| x.min(3))
                    .sum::<usize>();
                let k = if pos == 0 {
                    0
                } else {
                    sum.div_ceil(2).min(4)
                        + match x + y {
                            1 => 1,
                            2..=3 => 6,
                            _ => 21,
                        }
                };
                s.read(&mut self.base[p * 42 + k])?
            };
            if v == 3 {
                let k = neighbors.iter().sum::<usize>().div_ceil(2).min(6)
                    + if pos == 0 {
                        0
                    } else if x < 2 && y < 2 {
                        7
                    } else {
                        14
                    };
                for _ in 0..4 {
                    let d = s.read(&mut self.br[21 * p + k])?;
                    v += d;
                    if d != 3 {
                        break;
                    }
                }
            }
            q[pos] = v;
        }
        let mut signed = [0; 16];
        let mut level = 0;
        for &pos in &SCAN[..n] {
            let mut v = q[pos];
            if v == 0 {
                continue;
            }
            let negative = if pos == 0 {
                let ctx = match top.sign + left.sign {
                    0 => 0,
                    1.. => 2,
                    _ => 1,
                };
                s.read(&mut self.sign[p * 3 + ctx])?
            } else {
                bit(s)?
            };
            if v == 15 {
                let mut len = 0;
                while bit(s)? == 0 {
                    len += 1;
                    if len > 19 {
                        return None;
                    }
                }
                let mut x = 1;
                for _ in 0..len {
                    x = x * 2 + bit(s)?
                }
                v = x + 14;
            }
            level += v;
            signed[pos] = if negative == 1 { -(v as i32) } else { v as i32 };
        }
        *top = Edge {
            level: level.min(63),
            sign: signed[0].signum(),
        };
        *left = *top;
        Some(inverse(signed))
    }
}
