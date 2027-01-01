//! SBR frequency tables, low-band patches and envelope time grids.

use super::*;
fn geometric(a: usize, b: usize, n: usize) -> Option<Vec<usize>> {
    if n == 0 || b <= a {
        return None;
    }
    let mut last = a;
    let mut v = vec![];
    for i in 1..=n {
        let x = (a as f64 * (b as f64 / a as f64).powf(i as f64 / n as f64)).round() as usize;
        v.push(x.checked_sub(last)?);
        last = x
    }
    v.sort_unstable();
    Some(v)
}

fn start_band(rate: usize) -> Option<(usize, usize)> {
    let row = match rate {
        16000 => 0,
        22050 => 1,
        24000 => 2,
        32000 => 3,
        44100 | 48000 | 64000 => 4,
        88200 | 96000 => 5,
        _ => return None,
    };
    let base = if rate < 32000 {
        3000
    } else if rate < 64000 {
        4000
    } else {
        5000
    };
    Some((row, base))
}

fn bounds(rate: usize, start: usize, stop: usize) -> Option<(usize, usize)> {
    let (row, base) = start_band(rate)?;
    let k0 = ((128 * base + rate / 2) / rate) as i32 + OFFSET[row][start];
    if !(1..=32).contains(&k0) {
        return None;
    }
    let k0 = k0 as usize;
    let low = (256 * base + rate / 2) / rate;
    let k2 = if stop >= 14 {
        k0 * (stop - 12)
    } else {
        low + geometric(low, 64, 13)?[..stop].iter().sum::<usize>()
    }
    .min(64);
    if k2 <= k0 {
        return None;
    }

    Some((k0, k2))
}
fn linear(k0: usize, k2: usize, alter: bool) -> Option<Vec<usize>> {
    let step = if alter { 2 } else { 1 };
    let n = 2 * ((k2 - k0 + (step - 1)) / (2 * step));
    if n == 0 {
        return None;
    }
    let mut w = vec![step; n];
    if k0 + n * step > k2 {
        for v in w.iter_mut().take(k0 + n * step - k2) {
            *v -= 1
        }
    } else {
        for v in w.iter_mut().rev().take(k2 - k0 - n * step) {
            *v += 1
        }
    }

    Some(w)
}
fn logarithmic(k0: usize, k2: usize, scale: usize, alter: bool) -> Option<Vec<usize>> {
    let split = if k2 * 10000 > k0 * 22449 { 2 * k0 } else { k2 };
    let bands = |l: usize, h: usize, warp: f64| {
        2 * ((7 - scale) as f64 * (h as f64 / l as f64).log2() / warp).round() as usize
    };
    let mut a = geometric(k0, split, bands(k0, split, 1.))?;
    if split < k2 {
        let mut b = geometric(split, k2, bands(split, k2, if alter { 1.3 } else { 1. }))?;
        let end = b.len() - 1;
        let d = a.last()?.saturating_sub(b[0]).min((b[end] - b[0]) / 2);
        b[0] += d;
        b[end] -= d;
        b.sort_unstable();
        a.extend(b)
    }

    Some(a)
}
fn master(edges: (usize, usize), scale: usize, alter: bool, cross: usize) -> Option<Vec<usize>> {
    let (k0, k2) = edges;
    let mut widths = if scale == 0 {
        linear(k0, k2, alter)?
    } else {
        logarithmic(k0, k2, scale, alter)?
    };
    if widths.contains(&0) || cross >= widths.len() {
        return None;
    }
    widths.insert(0, k0);
    for i in 1..widths.len() {
        widths[i] += widths[i - 1]
    }

    Some(widths)
}
fn coarse(high: &[usize], nq: usize) -> Option<(Vec<usize>, Vec<usize>)> {
    let k2 = *high.last()?;
    let kx = high[0];
    if kx > 32 {
        return None;
    }
    let n = high.len() - 1;
    let mut low = vec![kx];
    for i in 1..=n.div_ceil(2) {
        low.push(high[2 * i - n % 2])
    }
    let count = ((nq as f64 * (k2 as f64 / kx as f64).log2()).round() as usize).clamp(1, 5);
    let mut noise = vec![kx];
    let mut j = 0;
    for i in 0..count {
        j += (low.len() - 1 - j) / (count - i);
        noise.push(low[j])
    }

    Some((low, noise))
}
fn patches(widths: &[usize], kx: usize, rate: usize) -> Option<Vec<usize>> {
    let (k0, k2) = (widths[0], *widths.last()?);
    let mut source = vec![0; 64];
    let mut dst = kx;
    let goal = (2048000 + rate / 2) / rate;
    let mut limit = widths.iter().copied().find(|&v| v >= goal).unwrap_or(k2);
    while dst < k2 {
        let end = widths
            .iter()
            .copied()
            .rev()
            .find(|&e| e <= limit && e > dst && e - dst + ((e + k0) & 1) < k0);
        if end.is_none() && limit < k2 {
            limit = k2;
            continue;
        }
        let e = end?;
        let src = k0.checked_sub((e - dst) + ((e + k0) & 1))?;

        for (i, v) in source[dst..e].iter_mut().enumerate() {
            *v = src + i
        }
        dst = e;
        if limit.saturating_sub(dst) < 3 {
            limit = k2
        }
    }

    Some(source)
}
impl Header {
    fn options(r: &mut Bits) -> Option<(usize, bool, usize, Self)> {
        let extra = r.flag()?;
        let ext = r.flag()?;
        let (scale, alter, nq) = if extra {
            (r.get(2)?, r.flag()?, r.get(2)?)
        } else {
            (2, true, 2)
        };
        let (limiter, gain, interp, smooth) = if ext {
            (r.get(2)?, r.get(2)?, r.flag()?, !r.flag()?)
        } else {
            (2, 2, true, true)
        };

        let settings = Self {
            limiter,
            gain,
            interp,
            smooth,
            ..Self::default()
        };
        Some((scale, alter, nq, settings))
    }
    pub(super) fn parse(r: &mut Bits, rate: usize) -> Option<Self> {
        let amp = r.flag()?;
        let start = r.get(4)?;
        let stop = r.get(4)?;
        let cross = r.get(3)?;
        r.skip(2)?;
        let (scale, alter, nq, ext) = Self::options(r)?;
        let edges = bounds(rate, start, stop)?;
        let widths = master(edges, scale, alter, cross)?;
        let high = widths[cross..].to_vec();
        let (low, noise) = coarse(&high, nq)?;
        let source = patches(&widths, high[0], rate)?;
        Some(Self {
            amp,
            high,
            low,
            noise,
            source,
            ..ext
        })
    }
}

impl Grid {
    fn edges(r: &mut Bits, class: usize) -> Option<Vec<usize>> {
        let start = if class >= 2 { 2 * r.get(2)? } else { 0 };
        let end = if class & 1 != 0 {
            32 + 2 * r.get(2)?
        } else {
            32
        };
        let l = if class >= 2 { r.get(2)? } else { 0 };
        let h = if class & 1 != 0 { r.get(2)? } else { 0 };
        let n = 1 + l + h;
        if n > 5 {
            return None;
        }
        let mut edges = vec![0; n + 1];
        edges[0] = start;
        edges[n] = end;
        for i in 1..=l {
            edges[i] = edges[i - 1] + 4 + 4 * r.get(2)?
        }
        for i in 1..=h {
            edges[n - i] = edges[n - i + 1].checked_sub(4 + 4 * r.get(2)?)?
        }
        Some(edges)
    }
    fn variable(r: &mut Bits, class: usize) -> Option<(Vec<usize>, Vec<bool>, usize)> {
        let edges = Self::edges(r, class)?;
        let n = edges.len() - 1;
        let pointer = r.get(n.ilog2() as usize + 1)?;
        let mut fine = vec![];
        for _ in 0..n {
            fine.push(r.flag()?)
        }
        if class == 1 {
            fine.reverse()
        }

        Some((edges, fine, pointer))
    }
    fn division(n: usize, class: usize, pointer: usize) -> Option<usize> {
        let split = if n == 1 {
            1
        } else {
            match class {
                0 => n / 2,
                2 => match pointer {
                    0 => 1,
                    1 => n - 1,
                    _ => pointer - 1,
                },
                _ => {
                    if pointer <= 1 {
                        n - 1
                    } else {
                        (n + 1).checked_sub(pointer)?
                    }
                }
            }
        };
        if split > n {
            return None;
        }

        Some(split)
    }
    pub(super) fn parse(r: &mut Bits) -> Option<Self> {
        let class = r.get(2)?;
        let (edges, fine, pointer) = if class == 0 {
            let n = 1 << r.get(2)?;
            if n > 4 {
                return None;
            }

            let edges = (0..=n).map(|i| 32 * i / n).collect();
            (edges, vec![r.flag()?; n], 0)
        } else {
            Self::variable(r, class)?
        };
        if edges.windows(2).any(|w| w[0] >= w[1]) {
            return None;
        }
        let n = fine.len();
        let split = Self::division(n, class, pointer)?;
        Some(Self {
            edges,
            fine,
            split,
            attack: match class {
                2 if pointer > 1 => Some(pointer - 1),
                1 | 3 if pointer != 0 => Some((n + 1).checked_sub(pointer)?),
                _ => None,
            },
            ..Self::default()
        })
    }
}
