use super::*;
pub fn update(r: &mut Bool, p: &mut Node) -> Option<()> {
    if !r.bit(252)? {
        return Some(());
    }
    let code = if !r.flag()? {
        r.take(4)?
    } else if !r.flag()? {
        16 + r.take(4)?
    } else if !r.flag()? {
        32 + r.take(5)?
    } else {
        let v = r.take(7)?;
        if v < 65 {
            64 + v
        } else {
            2 * v - 1 + r.flag()? as usize
        }
    };
    let n = MAP[code];
    let old = p.value as usize - 1;
    let m = old.min(254 - old);
    let delta = if n > 2 * m {
        n
    } else if n % 2 == 0 {
        m + n / 2
    } else {
        m - n.div_ceil(2)
    };
    p.value = if old <= 127 {
        (1 + delta) as u8
    } else {
        (255 - delta) as u8
    };
    Some(())
}
const EXTRA: [&[u8]; 6] = [
    &[159],
    &[165, 145],
    &[173, 148, 140],
    &[176, 155, 140, 135],
    &[180, 157, 141, 134, 130],
    &[
        254, 254, 254, 252, 249, 243, 230, 196, 177, 153, 140, 133, 130, 129,
    ],
];
fn value(r: &mut Bool, p: u8, depth: usize) -> Option<i32> {
    let mut q = [0; 8];
    for (i, v) in q.iter_mut().enumerate() {
        let k = (p as usize - 1) / 2 * 8 + i;
        *v = if p % 2 == 1 {
            PARETO[k]
        } else {
            ((PARETO[k] as u16 + PARETO[k + 8] as u16) >> 1) as u8
        }
    }
    let token = r.tree(
        &[2, 6, -2, 4, -3, -4, 8, 10, -5, -6, 12, 14, -7, -8, -9, -10],
        &q,
    )?;
    if token < 5 {
        return Some(token as i32);
    }
    let mut v = 0;
    if token == 10 {
        for _ in 8..depth {
            v = 2 * v + r.bit(255)? as i32
        }
    }
    for &prob in EXTRA[token - 5] {
        v = v * 2 + r.bit(prob)? as i32
    }
    Some(v + [5, 7, 11, 19, 35, 67][token - 5])
}
fn scan(size: usize, ty: usize) -> &'static [usize] {
    match (size, ty) {
        (0, 1) => &R4,
        (0, 2) => &C4,
        (0, _) => &S4,
        (1, 1) => &R8,
        (1, 2) => &C8,
        (1, _) => &S8,
        (2, 1) => &R16,
        (2, 2) => &C16,
        (2, _) => &S16,
        _ => &S32,
    }
}
pub fn coeff(
    r: &mut Bool,
    h: &Header,
    seg: usize,
    size: usize,
    ty: usize,
    dc: usize,
    plane: usize,
    inter: bool,
    data: &mut [i32],
) -> Option<bool> {
    let n = 4 << size;
    let mut energy = [0; 1024];
    let mut nonzero = false;
    let mut check = true;
    let start = ((size * 2 + usize::from(plane != 0)) * 2 + inter as usize) * 108;
    for (i, &pos) in scan(size, ty).iter().enumerate() {
        let ctx = if i == 0 {
            dc
        } else if pos < n {
            energy[pos - 1]
        } else if pos % n == 0 || ty == 2 {
            energy[pos - n]
        } else if ty == 1 {
            energy[pos - 1]
        } else {
            (1 + energy[pos - n] + energy[pos - 1]) / 2
        };
        let band = match i {
            0 => 0,
            1..=2 => 1,
            3..=5 => 2,
            6..=9 => 3,
            _ if i < if size == 0 { 13 } else { 21 } => 4,
            _ => 5,
        };
        let p = &h.prob.coeff[start + (band * 6 + ctx) * 3..];
        if check && !p[0].read(r)? {
            break;
        }
        check = p[1].read(r)?;
        if !check {
            continue;
        }
        let v = if !p[2].read(r)? {
            1
        } else {
            value(r, p[2].value, h.depth)?
        };
        energy[pos] = match v {
            1 => 1,
            2 => 2,
            3 | 4 => 3,
            5..=10 => 4,
            _ => 5,
        };
        nonzero = true;
        let scale = h.q[seg][usize::from(plane > 0)][usize::from(i > 0)];
        let x = i32::try_from(v as i64 * scale as i64 / if n == 32 { 2 } else { 1 }).ok()?;
        data[pos] = if r.flag()? { -x } else { x };
    }
    Some(nonzero)
}
