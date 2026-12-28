use super::*;
pub(super) type Mv = [i32; 2];
#[derive(Clone)]
pub(super) struct Motion {
    pub intra: [Node; 4],
    pub y: [Node; 36],
    pub(super) mode: [Node; 21],
    pub(super) filter: [Node; 8],
    pub(super) single: [Node; 10],
    pub(super) comp: [Node; 5],
    pub(super) comp_ref: [Node; 5],
    pub(super) mv: [Node; 69],
}
impl Default for Motion {
    fn default() -> Self {
        Self {
            intra: [9, 102, 187, 225].map(Node::new),
            y: Y.map(Node::new),
            mode: [
                2, 173, 34, 7, 145, 85, 7, 166, 63, 7, 94, 66, 8, 64, 46, 17, 81, 31, 25, 29, 30,
            ]
            .map(Node::new),
            filter: [235, 162, 36, 255, 34, 3, 149, 144].map(Node::new),
            comp: [239, 183, 119, 96, 41].map(Node::new),
            comp_ref: [50, 126, 123, 221, 226].map(Node::new),
            single: [33, 16, 77, 74, 142, 142, 172, 170, 238, 247].map(Node::new),
            mv: [
                32, 64, 96, 128, 224, 144, 192, 168, 192, 176, 192, 198, 198, 245, 216, 136, 140,
                148, 160, 176, 192, 224, 234, 234, 240, 128, 216, 128, 176, 160, 176, 176, 192,
                198, 198, 208, 208, 136, 140, 148, 160, 176, 192, 224, 234, 234, 240, 128, 128, 64,
                96, 112, 64, 64, 96, 64, 128, 128, 64, 96, 112, 64, 64, 96, 64, 160, 128, 160, 128,
            ]
            .map(Node::new),
        }
    }
}
pub fn header(h: &mut Header, r: &mut Bool) -> Option<()> {
    let p = &mut h.prob.motion;
    for v in &mut p.mode {
        entropy::update(r, v)?
    }
    if h.filter == 4 {
        for v in &mut p.filter {
            entropy::update(r, v)?
        }
    }
    for v in &mut p.intra {
        entropy::update(r, v)?
    }
    if (h.bias[1] != h.bias[2] || h.bias[1] != h.bias[3]) && r.flag()? {
        h.ref_mode = 1 + r.flag()? as usize;
    }
    if h.ref_mode == 2 {
        for value in &mut p.comp {
            entropy::update(r, value)?
        }
    }
    if h.ref_mode != 1 {
        for value in &mut p.single {
            entropy::update(r, value)?
        }
    }
    if h.ref_mode != 0 {
        for value in &mut p.comp_ref {
            entropy::update(r, value)?
        }
    }
    for v in p.y.iter_mut().chain(&mut h.prob.partition) {
        entropy::update(r, v)?
    }
    for v in &mut p.mv[..if h.hp { 69 } else { 65 }] {
        if r.bit(252)? {
            v.value = (2 * r.take(7)? + 1) as u8
        }
    }
    Some(())
}
fn hp(h: &Header, mv: Mv) -> bool {
    h.hp && mv.iter().all(|v| v.abs() < 64)
}
fn delta(r: &mut Bool, h: &Header, mut base: Mv) -> Option<Mv> {
    let p = &h.prob.motion.mv;
    let joint = tree(r, &[0, 2, -1, 4, -2, -3], p)?;
    let high = hp(h, base);
    for i in 0..2 {
        if joint & (2 >> i) == 0 {
            continue;
        }
        let q = &p[3 + i * 22..];
        let sign = q[0].read(r)?;
        let class = tree(
            r,
            &[
                0, 2, -1, 4, 6, 8, -2, -3, 10, 12, -4, -5, -6, 14, 16, 18, -7, -8, -9, -10,
            ],
            &q[1..],
        )?;
        let (d, offset) = if class == 0 {
            let bit = q[11].read(r)? as usize;
            (bit, bit * 3)
        } else {
            let mut d = 1 << class;
            for k in 0..class {
                d |= (q[12 + k].read(r)? as usize) << k
            }
            (d, 6)
        };
        let frac = tree(r, &[0, 2, -1, 4, -2, -3], &p[47 + i * 9 + offset..])?;
        // Large predictors imply a low bit of one. The motion histogram
        // includes that bit even though the stream omits it.
        if !high && h.hp {
            p[65 + i * 2 + usize::from(class > 0)].record(true)
        }
        let last = !high || p[65 + i * 2 + usize::from(class > 0)].read(r)?;
        base[i] += ((d * 8 + frac * 2 + last as usize + 1) as i32) * if sign { -1 } else { 1 }
    }
    Some(base)
}
fn size(c: &Cell) -> usize {
    match (c.w, c.h) {
        (4, 4) => 0,
        (4, 8) => 1,
        (8, 4) => 2,
        (8, 8) => 3,
        (8, 16) => 4,
        (16, 8) => 5,
        (16, 16) => 6,
        (16, 32) => 7,
        (32, 16) => 8,
        (32, 32) => 9,
        (32, 64) => 10,
        (64, 32) => 11,
        _ => 12,
    }
}
fn refs(
    pic: &Picture,
    h: &Header,
    c: &Cell,
    x: usize,
    y: usize,
    sub: Option<usize>,
) -> (usize, [Mv; 2]) {
    let mut counter = 0;
    let mut candidates = [[0; 2]; 2];
    let mut count = 0;
    let mut push = |mv: Mv| {
        if count == 0 || count == 1 && mv != candidates[0] {
            candidates[count] = mv;
            count += 1
        }
    };
    for same in [true, false] {
        for (i, offset) in SEARCH[size(c)].chunks_exact(2).enumerate() {
            let (row, col) = (y as i32 + offset[0], x as i32 + offset[1]);
            if row < 0 || col < pic.start as i32 || row >= pic.rows as i32 || col >= pic.end as i32
            {
                continue;
            }
            let v = pic.cells[row as usize * pic.cols + col as usize];
            if i < 2 && same {
                counter += if v.reference == 0 {
                    9
                } else {
                    [0, 0, 3, 1][v.motion]
                }
            }
            let k = if same && i < 2 {
                if let Some(b) = sub {
                    if offset[1] == 0 {
                        2 + b % 2
                    } else {
                        1 + b / 2 * 2
                    }
                } else {
                    3
                }
            } else {
                3
            };
            for (id, mv) in [(v.reference, v.mv[k]), (v.second, v.mv2[k])] {
                if id == 0
                    || (id == c.reference) != same
                    || !same && id == v.second && mv == v.mv[k]
                {
                    continue;
                }
                push(if h.bias[c.reference] != h.bias[id] {
                    mv.map(|n| -n)
                } else {
                    mv
                })
            }
        }
        if let Some(prev) = &h.previous {
            let v = prev
                .cells
                .get(y * pic.cols + x)
                .copied()
                .unwrap_or_default();
            for (id, mv) in [(v.reference, v.mv[3]), (v.second, v.mv2[3])] {
                if id == 0
                    || (id == c.reference) != same
                    || !same && id == v.second && mv == v.mv[3]
                {
                    continue;
                }
                push(if h.bias[c.reference] != h.bias[id] {
                    mv.map(|n| -n)
                } else {
                    mv
                })
            }
        }
    }
    for mv in &mut candidates {
        mv[0] = mv[0].clamp(
            -128 - 64 * y as i32,
            128 + 64 * (pic.rows as i32 - y as i32 - c.h.div_ceil(8) as i32),
        );
        mv[1] = mv[1].clamp(
            -128 - 64 * x as i32,
            128 + 64 * (pic.cols as i32 - x as i32 - c.w.div_ceil(8) as i32),
        );
        if sub.is_none() && !hp(h, *mv) {
            *mv = mv.map(|v| v / 2 * 2)
        }
    }
    if let Some(k) = sub
        && k > 0
    {
        let prior = if k == 3 { c.mv[2] } else { c.mv[0] };
        let mut near = [0, 0];
        for v in c.mv[..if k == 3 { 2 } else { 0 }]
            .iter()
            .rev()
            .chain(candidates.iter())
        {
            if *v != prior {
                near = *v;
                break;
            }
        }
        candidates = [prior, near]
    }
    (
        match counter {
            0 => 2,
            1 | 4 => 3,
            2 => 4,
            3 => 1,
            6 => 0,
            18 => 6,
            _ => 5,
        },
        candidates,
    )
}
pub fn modes(
    r: &mut Bool,
    h: &Header,
    pic: &Picture,
    x: usize,
    y: usize,
    c: &mut Cell,
    a: Cell,
    l: Cell,
) -> Option<()> {
    let prob = &h.prob.motion;
    if let Some(id) = h.seg.feature(c.seg, 2) {
        c.reference = id as usize
    } else {
        let mut neighbors = vec![];
        if y > 0 {
            neighbors.push(a)
        }
        if x > pic.start {
            neighbors.push(l)
        }
        (c.reference, c.second) = references(r, h, neighbors)?;
    }
    let alt = |c: &Cell| Cell {
        reference: c.second,
        mv: c.mv2,
        ..*c
    };
    let base2 = if c.second > 0 {
        refs(pic, h, &alt(c), x, y, None).1
    } else {
        [[0; 2]; 2]
    };
    let (ctx, base) = refs(pic, h, c, x, y, None);
    let decode = |r: &mut Bool| tree(r, &[-2, 2, 0, 4, -1, -3], &prob.mode[ctx * 3..]);
    let small = c.w < 8 || c.h < 8;
    if h.seg.feature(c.seg, 3).is_some() {
        if small {
            return None;
        }
        c.motion = 2
    } else if !small {
        c.motion = decode(r)?
    }
    c.filter = if h.filter == 4 {
        let u = if a.reference != 0 { a.filter } else { 3 };
        let v = if l.reference != 0 { l.filter } else { 3 };
        let ctx = if u == v || v == 3 {
            u
        } else if u == 3 {
            v
        } else {
            3
        };
        tree(r, &[0, 2, -1, -2], &prob.filter[ctx * 2..])?
    } else {
        h.filter
    };
    let (w, bh) = (c.w.min(8) / 4, c.h.min(8) / 4);
    for j in (0..2).step_by(bh) {
        for i in (0..2).step_by(w) {
            if small {
                c.motion = decode(r)?
            }
            let mv = match c.motion {
                2 => [0; 2],
                3 => delta(r, h, base[0])?,
                k if small => refs(pic, h, c, x, y, Some(2 * j + i)).1[k],
                k => base[k],
            };
            let mv2 = if c.second == 0 {
                [0; 2]
            } else {
                match c.motion {
                    2 => [0; 2],
                    3 => delta(r, h, base2[0])?,
                    k if small => refs(pic, h, &alt(c), x, y, Some(2 * j + i)).1[k],
                    k => base2[k],
                }
            };
            for row in j..j + bh {
                c.mv2[row * 2 + i..row * 2 + i + w].fill(mv2);
                c.mv[row * 2 + i..row * 2 + i + w].fill(mv)
            }
        }
    }
    Some(())
}
pub fn render(
    p: &mut Plane,
    source: &Plane,
    cell: Cell,
    x: usize,
    y: usize,
    (dx, dy): (usize, usize),
    n: usize,
    average: bool,
) {
    for j in (0..n).step_by(4) {
        for i in (0..n).step_by(4) {
            let mv = if dx == 1 {
                cell.mv[((y + j) % 8 / 4) * 2 + (x + i) % 8 / 4]
            } else if dy == 1 {
                // VP9 8.5.2.1 uses indices (1, 2) for the lower 4:2:2 block.
                let row = (y + j) % 8 / 4;
                std::array::from_fn(|k| {
                    let sum = cell.mv[row][k] + cell.mv[row + 1][k];
                    (sum + sum.signum()) / 2
                })
            } else {
                std::array::from_fn(|k| {
                    let sum = cell.mv.iter().map(|m| m[k]).sum::<i32>();
                    (sum + sum.signum() * 2) / 4
                })
            };
            let [my, mx] = [mv[0] * (2 / dy as i32), mv[1] * (2 / dx as i32)];
            let (sx, sy) = ((x + i) as i32 + (mx >> 4), (y + j) as i32 + (my >> 4));
            let tap = |n: i32| TAPS[cell.filter * 16 + (n & 15) as usize];
            let read = |col: i32, row: i32| {
                source.data[row.clamp(0, source.height as i32 - 1) as usize * source.stride
                    + col.clamp(0, source.width as i32 - 1) as usize] as i32
            };
            for a in 0..4 {
                let mut tmp = [0; 11];
                for (b, line) in tmp.iter_mut().enumerate() {
                    let yy = sy + b as i32 - 3;
                    *line = if mx & 15 == 0 {
                        read(sx + a, yy)
                    } else {
                        ((64 + tap(mx)
                            .iter()
                            .enumerate()
                            .map(|(k, &v)| v * read(sx + a + k as i32 - 3, yy))
                            .sum::<i32>())
                            >> 7)
                            .clamp(0, p.max)
                    };
                }
                for b in 0..4 {
                    let v = if my & 15 == 0 {
                        tmp[b + 3]
                    } else {
                        (64 + tap(my)
                            .iter()
                            .zip(&tmp[b..])
                            .map(|(f, x)| f * x)
                            .sum::<i32>())
                            >> 7
                    };
                    let dst = &mut p.data[(y + j + b) * p.stride + x + i + a as usize];
                    let value = v.clamp(0, p.max);
                    *dst = if average {
                        ((*dst as i32 + value + 1) >> 1) as u16
                    } else {
                        value as u16
                    }
                }
            }
        }
    }
}
// VP9 8.3.2 reference selection. Sort neighbors by number of active
// references to share the symmetric above/left cases.
fn references(r: &mut Bool, h: &Header, mut neighbors: Vec<Cell>) -> Option<(usize, usize)> {
    let p = &h.prob.motion;
    let (fixed, u, v) = if h.bias[1] == h.bias[2] {
        (3, 1, 2)
    } else if h.bias[1] == h.bias[3] {
        (2, 1, 3)
    } else {
        (1, 2, 3)
    };
    let flip = h.bias[fixed];
    let variable = |c: Cell| {
        if c.second > 0 && !flip {
            c.second
        } else {
            c.reference
        }
    };
    let dual = |c: Cell| c.second != 0;
    let has = |c: Cell, id| usize::from(c.reference == id || c.second == id);
    let n = neighbors.len();
    neighbors.sort_by_key(|c| (c.second > 0, c.reference != 0));
    let ctx = match neighbors.as_slice() {
        [] => 1,
        &[a] => {
            if dual(a) {
                3
            } else {
                has(a, fixed)
            }
        }
        &[a, b] => {
            if dual(a) {
                4
            } else if dual(b) {
                2 + usize::from(a.reference == 0 || a.reference == fixed)
            } else {
                has(a, fixed) ^ has(b, fixed)
            }
        }
        _ => return None,
    };
    let compound = h.ref_mode == 1 || h.ref_mode == 2 && p.comp[ctx].read(r)?;
    neighbors.retain(|c| c.reference != 0);
    if compound {
        let ctx = match neighbors.as_slice() {
            [] => 2,
            &[a] => {
                let other = usize::from(variable(a) != v);
                if n == 2 {
                    1 + 2 * other
                } else {
                    (3 + dual(a) as usize) * other
                }
            }
            &[a, b] => {
                let (z, t) = (variable(a), variable(b));
                if z == v && t == v {
                    0
                } else if !dual(b) {
                    if (z == fixed && t == u) || (z == u && t == fixed) {
                        4
                    } else if z == t {
                        3
                    } else {
                        1
                    }
                } else if !dual(a) {
                    if t == v {
                        1
                    } else if z == v {
                        2
                    } else {
                        4
                    }
                } else if z == t {
                    4
                } else {
                    2
                }
            }
            _ => return None,
        };
        let var = if p.comp_ref[ctx].read(r)? { v } else { u };
        return Some(if flip { (var, fixed) } else { (fixed, var) });
    }
    let (one, two) = match neighbors.as_slice() {
        [] => (2, 2),
        &[a] if dual(a) => (
            1 + has(a, 1),
            if n == 2 {
                1 + 2 * has(a, 2)
            } else {
                3 * has(a, 2)
            },
        ),
        &[a] => (
            4 * has(a, 1),
            if a.reference == 1 {
                1 + n
            } else {
                4 * has(a, 2)
            },
        ),
        &[a, b] if dual(a) => (
            1 + (has(a, 1) | has(b, 1)),
            if (a.reference, a.second) == (b.reference, b.second) {
                3 * has(a, 2)
            } else {
                2
            },
        ),
        &[a, b] if dual(b) => (
            3 * has(a, 1) + has(b, 1),
            match a.reference {
                1 => 1 + 2 * has(b, 2),
                2 => 3 + has(b, 2),
                _ => has(b, 2),
            },
        ),
        &[a, b] => {
            let lasts = has(a, 1) + has(b, 1);
            (
                2 * lasts,
                match lasts {
                    2 => 3,
                    1 => 4 * (has(a, 2) + has(b, 2)),
                    _ => 2 * (has(a, 2) + has(b, 2)),
                },
            )
        }
        _ => return None,
    };
    Some((
        if p.single[2 * one].read(r)? {
            2 + p.single[2 * two + 1].read(r)? as usize
        } else {
            1
        },
        0,
    ))
}
