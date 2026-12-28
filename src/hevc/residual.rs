use super::*;
fn order(n: usize, scan: usize) -> Vec<(usize, usize)> {
    if scan != 0 {
        return (0..n * n)
            .map(|i| {
                if scan == 1 {
                    (i % n, i / n)
                } else {
                    (i / n, i % n)
                }
            })
            .collect();
    }
    let mut result = Vec::with_capacity(n * n);
    for s in 0..2 * n - 1 {
        for x in s.saturating_sub(n - 1)..=s.min(n - 1) {
            result.push((x, s - x))
        }
    }
    result
}
fn prefix(r: &mut Reader, idx: usize, l: usize, ch: bool) -> Option<usize> {
    let (base, shift) = if ch {
        (15, l - 2)
    } else {
        (3 * (l - 2) + ((l - 1) >> 2), (l + 1) >> 2)
    };
    let mut v = 0;
    while v < 2 * l - 1 && r.bin(idx + base + (v >> shift))? != 0 {
        v += 1
    }
    Some(v)
}
fn suffix(r: &mut Reader, n: usize) -> Option<usize> {
    if n < 4 {
        return Some(n);
    }
    let bits = (n >> 1) - 1;
    Some(((2 + n % 2) << bits) + r.raw(bits)?)
}
fn remaining(r: &mut Reader, rice: usize) -> Option<i32> {
    let mut n = 0;
    while r.bypass()? != 0 {
        n += 1;
        if n > 19 {
            return None;
        }
    }
    let v = if n < 3 {
        (n << rice) + r.raw(rice)?
    } else {
        ((2 + (1 << (n - 3))) << rice) + r.raw(n - 3 + rice)?
    };
    (v <= 65535).then_some(v as i32)
}
fn sig(x: usize, y: usize, prev: usize, l: usize, scan: usize, ch: bool) -> usize {
    let base = SIG + if ch { 27 } else { 0 };
    if l == 2 {
        return base + [0, 1, 4, 5, 2, 3, 4, 5, 6, 6, 8, 8, 7, 7, 8, 8][4 * y + x];
    }
    if x + y == 0 {
        return base;
    }
    let (a, b) = (x % 4, y % 4);
    let v = match prev {
        0 => {
            if a + b == 0 {
                2
            } else {
                usize::from(a + b < 3)
            }
        }
        1 => 2usize.saturating_sub(b),
        2 => 2usize.saturating_sub(a),
        _ => 2,
    };
    base + v
        + if ch {
            if l == 3 { 9 } else { 12 }
        } else {
            3 * usize::from(x >= 4 || y >= 4)
                + if l != 3 {
                    21
                } else if scan == 0 {
                    9
                } else {
                    15
                }
        }
}
pub fn read(r: &mut Reader, l: usize, ch: bool, mode: usize, hide: bool) -> Option<Vec<i32>> {
    let n = 1 << l;
    let scan = if l > 3 || ch && l == 3 {
        0
    } else {
        match mode {
            6..=14 => 2,
            22..=30 => 1,
            _ => 0,
        }
    };
    let px = prefix(r, LASTX, l, ch)?;
    let py = prefix(r, LASTY, l, ch)?;
    let mut last = (suffix(r, px)?, suffix(r, py)?);
    if scan == 2 {
        last = (last.1, last.0)
    }
    let mut out = vec![0; n * n];
    let groups = order(n / 4, scan);
    let pattern = order(4, scan);
    let end = groups.iter().position(|&p| p == (last.0 / 4, last.1 / 4))?;
    let mut flags = [[0; 9]; 9];
    let mut c1 = 1usize;
    for k in (0..=end).rev() {
        let (gx, gy) = groups[k];
        let prev = flags[gy][gx + 1] + 2 * flags[gy + 1][gx];
        let implicit = k == 0 || k == end;
        if !implicit && r.bin(GROUP + 2 * ch as usize + usize::from(prev != 0))? == 0 {
            continue;
        }
        flags[gy][gx] = 1;
        let mut entries = vec![];
        let limit = if k == end {
            pattern
                .iter()
                .position(|&p| p == (last.0 % 4, last.1 % 4))?
        } else {
            15
        };
        for j in (0..=limit).rev() {
            let (a, b) = pattern[j];
            let (x, y) = (4 * gx + a, 4 * gy + b);
            if (x, y) == last
                || j == 0 && !implicit && entries.is_empty()
                || r.bin(sig(x, y, prev, l, scan, ch))? != 0
            {
                entries.push((j, y * n + x))
            }
        }
        if entries.is_empty() {
            continue;
        }
        let set = if ch {
            4
        } else if k > 0 {
            2
        } else {
            0
        } + usize::from(c1 == 0);
        c1 = 1;
        let mut vals = [1; 16];
        let mut big = None;
        for (i, v) in vals.iter_mut().enumerate().take(entries.len().min(8)) {
            if r.bin(GT1 + 4 * set + c1)? != 0 {
                c1 = 0;
                *v = 2;
                big.get_or_insert(i);
            } else if c1 != 0 {
                c1 = (c1 + 1).min(3)
            }
        }
        if let Some(i) = big {
            vals[i] += r.bin(GT2 + set)? as i32
        }
        let hidden = hide && entries[0].0 - entries.last()?.0 > 3;
        let count = entries.len() - hidden as usize;
        let signs = r.raw(count)?;
        let mut rice = 0;
        let mut sum = 0;
        for (i, &(_, pos)) in entries.iter().enumerate() {
            let mut v = vals[i];
            if v == if i >= 8 {
                1
            } else if big == Some(i) {
                3
            } else {
                2
            } {
                v += remaining(r, rice)?;
                if v > 3 << rice {
                    rice = (rice + 1).min(4)
                }
            }
            sum += v;
            let neg = if i == count {
                sum % 2 != 0
            } else {
                (signs >> (count - i - 1)) & 1 != 0
            };
            out[pos] = if neg { -v } else { v }
        }
    }
    Some(out)
}
pub fn inverse(
    mut a: Vec<i32>,
    l: usize,
    qp: usize,
    dst: bool,
    skip: bool,
    depth: usize,
) -> Vec<i32> {
    let n = 1 << l;
    let shift = depth + l - 5;
    let scale = ([40, 45, 51, 57, 64, 72][qp % 6] as i64) << (qp / 6 + 4);
    for v in &mut a {
        *v = (((*v as i64 * scale + (1 << (shift - 1))) >> shift).clamp(-32768, 32767)) as i32
    }
    if skip {
        let s = 15 - depth - l;
        return a.into_iter().map(|v| (v + (1 << (s - 1))) >> s).collect();
    }
    let weight = |k: usize, i: usize| -> i32 {
        if dst {
            return [
                [29, 55, 74, 84],
                [74, 74, 0, -74],
                [84, -29, -74, 55],
                [55, -84, 74, -29],
            ][k][i];
        }
        if k == 0 {
            return 64;
        }
        let v = (k * (2 * i + 1) * (32 / n)) % 128;
        let t = v.min(128 - v);
        if t == 32 {
            0
        } else if t < 32 {
            COS[t]
        } else {
            -COS[64 - t]
        }
    };
    let mut tmp = vec![0; n * n];
    for shift in [7, 20 - depth] {
        tmp.fill(0);
        for x in 0..n {
            for k in 0..n {
                let v = a[k * n + x];
                if v == 0 {
                    continue;
                }
                for i in 0..n {
                    tmp[x * n + i] += weight(k, i) * v
                }
            }
        }
        for v in &mut tmp {
            *v = ((*v + (1 << (shift - 1))) >> shift).clamp(-32768, 32767)
        }
        std::mem::swap(&mut a, &mut tmp)
    }
    a
}
