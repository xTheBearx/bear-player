use super::*;
pub fn modes(
    r: &mut Reader,
    pic: &mut Picture,
    x: usize,
    y: usize,
    n: usize,
    small: bool,
    ctb: usize,
) -> Option<usize> {
    let count = if small { 4 } else { 1 };
    let step = if small { n / 2 } else { n };
    let mut flags = [0; 4];
    for f in &mut flags[..count] {
        *f = r.bin(PREV)?
    }
    let mut first = 0;
    for (i, &f) in flags[..count].iter().enumerate() {
        let xx = x + i % 2 * step;
        let yy = y + i / 2 * step;
        let a = if xx > 0 && pic.cell(xx - 1, yy).region == pic.cell(xx, yy).region {
            pic.cell(xx - 1, yy).mode
        } else {
            1
        };
        let b = if yy % ctb != 0 {
            pic.cell(xx, yy - 1).mode
        } else {
            1
        };
        let mut pred = if a == b {
            if a < 2 {
                [0, 1, 26]
            } else {
                [a, 2 + ((a + 29) % 32), 2 + ((a - 1) % 32)]
            }
        } else {
            [
                a,
                b,
                if a != 0 && b != 0 {
                    0
                } else if a != 1 && b != 1 {
                    1
                } else {
                    26
                },
            ]
        };
        let mode = if f != 0 {
            let k = if r.bypass()? != 0 { 1 + r.bypass()? } else { 0 };
            pred[k]
        } else {
            let mut m = r.raw(5)?;
            pred.sort();
            for v in pred {
                if m >= v {
                    m += 1
                }
            }
            m
        };
        if i == 0 {
            first = mode
        }
        pic.fill(xx, yy, step, |v| v.mode = mode)
    }
    if r.bin(UV)? == 0 {
        Some(first)
    } else {
        let v = [0, 26, 10, 1][r.raw(2)?];
        Some(if v == first { 34 } else { v })
    }
}
pub fn predict(
    p: &mut Plane,
    x: usize,
    y: usize,
    n: usize,
    mode: usize,
    depth: usize,
    luma: bool,
    strong: bool,
) {
    let mut refs = [-1; 129];
    let start = 2 * n;
    for i in 0..=4 * n {
        let xx = (x + if i > start { i - start } else { 0 }).wrapping_sub(1);
        let yy = (y + start.saturating_sub(i)).wrapping_sub(1);
        if xx < p.w && yy < p.h && p.done[yy / 4 * (p.w / 4) + xx / 4] == p.region {
            refs[i] = p.data[yy * p.w + xx]
        }
    }
    let mut prev = refs
        .iter()
        .find(|&&v| v >= 0)
        .copied()
        .unwrap_or(1 << (depth - 1));
    for v in &mut refs[..=4 * n] {
        if *v < 0 { *v = prev } else { prev = *v }
    }
    if luma
        && n >= 8
        && mode != 1
        && mode.abs_diff(10).min(mode.abs_diff(26))
            > match n {
                8 => 7,
                16 => 1,
                _ => 0,
            }
    {
        let old = refs;
        let linear = n == 32
            && strong
            && (old[0] + old[64] - 2 * old[32]).abs() < 1 << (depth - 5)
            && (old[128] + old[64] - 2 * old[96]).abs() < 1 << (depth - 5);
        for i in 1..4 * n {
            refs[i] = if linear {
                let a = i / 64 * 64;
                let t = (i % 64) as i32;
                ((64 - t) * old[a] + t * old[a + 64] + 32) >> 6
            } else {
                (old[i - 1] + 2 * old[i] + old[i + 1] + 2) >> 2
            }
        }
    }
    let a = |i: usize| refs[start + 1 + i];
    let l = |i: usize| refs[start - 1 - i];
    let dc = ((0..n).map(|k| a(k) + l(k)).sum::<i32>() + n as i32) / (2 * n as i32);
    let vertical = mode >= 18;
    let dir = if vertical {
        mode as i32 - 26
    } else {
        10 - mode as i32
    };
    let abs = dir.unsigned_abs().min(8) as usize;
    let angle = dir.signum() * [0, 2, 5, 9, 13, 17, 21, 26, 32][abs];
    let inv = [0, 4096, 1638, 910, 630, 482, 390, 315, 256][abs];
    let sample = |k: i32| {
        let off = if k < 0 { -((-k * inv + 128) >> 8) } else { k };
        refs[(start as i32 + if vertical { off } else { -off }) as usize]
    };
    for j in 0..n {
        for i in 0..n {
            let (u, v) = if vertical { (i, j) } else { (j, i) };
            let val = match mode {
                0 => {
                    ((n - 1 - i) as i32 * l(j)
                        + (i + 1) as i32 * a(n)
                        + (n - 1 - j) as i32 * a(i)
                        + (j + 1) as i32 * l(n)
                        + n as i32)
                        / (2 * n as i32)
                }
                1 if !luma || n == 32 || i * j != 0 => dc,
                1 if i + j == 0 => (a(0) + 2 * dc + l(0) + 2) >> 2,
                1 => ((if i == 0 { l(j) } else { a(i) }) + 3 * dc + 2) >> 2,
                _ if luma && n < 32 && u == 0 && angle == 0 => {
                    sample(1) + (((if vertical { l(v) } else { a(v) }) - refs[start]) >> 1)
                }
                _ => {
                    let d = (v as i32 + 1) * angle;
                    let k = u as i32 + 1 + (d >> 5);
                    let f = d & 31;
                    if f == 0 {
                        sample(k)
                    } else {
                        ((32 - f) * sample(k) + f * sample(k + 1) + 16) >> 5
                    }
                }
            };
            p.data[(y + j) * p.w + x + i] = val.clamp(0, (1 << depth) - 1)
        }
    }
}
