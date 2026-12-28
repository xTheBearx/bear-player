use super::*;
const TC: [i32; 54] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 3,
    3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 9, 10, 11, 13, 14, 16, 18, 20, 22, 24,
];
fn deblock(p: &mut Plane, x: usize, y: usize, hor: bool, beta: i32, tc: i32, max: i32, ch: bool) {
    if tc == 0 {
        return;
    }
    let (step, along) = if hor { (p.w, 1) } else { (1, p.w) };
    let at = |j: usize, i: usize| y * p.w + x + j * along + step * i - 4 * step;
    let get = |j| std::array::from_fn::<_, 8, _>(|i| p.data[at(j, i)]);
    let mut strong = true;
    let mut dp = 0;
    let mut dq = 0;
    if !ch {
        for j in [0, 3] {
            let [p3, p2, p1, p0, q0, q1, q2, q3] = get(j);
            let u = (p2 - 2 * p1 + p0).abs();
            let v = (q2 - 2 * q1 + q0).abs();
            dp += u;
            dq += v;
            strong &= 2 * (u + v) < beta >> 2
                && (p3 - p0).abs() + (q3 - q0).abs() < beta >> 3
                && (p0 - q0).abs() < (5 * tc + 1) >> 1;
        }
        if dp + dq >= beta {
            return;
        }
    }
    let limit = (beta + beta / 2) >> 3;
    for j in 0..4 {
        let v: [i32; 8] = std::array::from_fn(|i| p.data[at(j, i)]);
        let [_, _, p1, p0, q0, q1, _, _] = v;
        let mut change = |i: usize, d: i32| p.data[at(j, i)] = (v[i] + d).clamp(0, max);
        if ch {
            let d = ((4 * (q0 - p0) + p1 - q1 + 4) >> 3).clamp(-tc, tc);
            change(3, d);
            change(4, -d)
        } else if strong {
            for s in [false, true] {
                let ix = |i| if s { 7 - i } else { i };
                let [a, b, c, d, e, f, _, _] = std::array::from_fn(|i| v[ix(i)]);
                for (k, t) in [
                    (3, (b + 2 * c + 2 * d + 2 * e + f + 4) >> 3),
                    (2, (b + c + d + e + 2) >> 2),
                    (1, (2 * a + 3 * b + c + d + e + 4) >> 3),
                ] {
                    change(ix(k), (t - v[ix(k)]).clamp(-2 * tc, 2 * tc))
                }
            }
        } else {
            let d = (9 * (q0 - p0) - 3 * (q1 - p1) + 8) >> 4;
            if d.abs() >= 10 * tc {
                continue;
            }
            let d = d.clamp(-tc, tc);
            change(3, d);
            change(4, -d);
            let half = tc / 2;
            if dp < limit {
                change(
                    2,
                    ((((v[1] + p0 + 1) >> 1) - p1 + d) >> 1).clamp(-half, half),
                )
            }
            if dq < limit {
                change(
                    5,
                    ((((v[6] + q0 + 1) >> 1) - q1 - d) >> 1).clamp(-half, half),
                )
            }
        }
    }
}
pub fn apply(f: &mut Frame) {
    let s = f.s;
    let max = (1 << s.depth) - 1;
    let scale = 1 << (s.depth - 8);
    let cols = s.w.div_ceil(1 << s.ctb);
    let settings = |x: usize, y: usize| f.sao[(y >> s.ctb) * cols + (x >> s.ctb)];
    let across = |a: BlockSettings, b: BlockSettings| {
        (a.tile == b.tile || f.p.tiles.as_ref().is_some_and(|t| t.across))
            && (a.slice == b.slice || b.across)
    };
    if f.sao.iter().any(|v| !v.disabled) {
        for hor in [false, true] {
            for y in (0..s.h).step_by(4) {
                for x in (0..s.w).step_by(4) {
                    let coord = if hor { y } else { x };
                    if coord == 0 || coord % 8 != 0 {
                        continue;
                    }
                    let a = f.pic.cell(x - usize::from(!hor), y - usize::from(hor));
                    let b = f.pic.cell(x, y);
                    let tu = coord % b.tu == 0;
                    let intra = a.mv == [None; 2] || b.mv == [None; 2];
                    let ops = settings(x, y);
                    if ops.disabled
                        || !across(settings(x - usize::from(!hor), y - usize::from(hor)), ops)
                        || a.loss
                        || b.loss
                        || !tu && !b.edge[hor as usize]
                        || !intra && !(tu && (a.coded || b.coded) || motion::different(a.mv, b.mv))
                    {
                        continue;
                    }
                    let qp = (a.qp + b.qp + 1) >> 1;
                    let idx = (qp + ops.beta).clamp(0, 51);
                    let beta = if idx < 16 {
                        0
                    } else if idx < 29 {
                        idx - 10
                    } else {
                        2 * idx - 38
                    };
                    let tc = TC[(qp + ops.tc + if intra { 2 } else { 0 }).clamp(0, 53) as usize];
                    deblock(
                        &mut f.pic.planes[0],
                        x,
                        y,
                        hor,
                        beta * scale,
                        tc * scale,
                        max,
                        false,
                    );
                    if intra && x % 8 == 0 && y % 8 == 0 && coord % 16 == 0 {
                        for i in 1..3 {
                            let tc = TC[(chroma(qp + f.p.chroma[i - 1]) + ops.tc + 2).clamp(0, 53)
                                as usize];
                            deblock(
                                &mut f.pic.planes[i],
                                x / 2,
                                y / 2,
                                hor,
                                0,
                                tc * scale,
                                max,
                                true,
                            )
                        }
                    }
                }
            }
        }
    }
    for (plane, p) in f.pic.planes.iter_mut().enumerate() {
        if !f.sao.iter().any(|v| v.sao[plane].kind != 0) {
            continue;
        }
        let src = p.data.clone();

        let d = if plane == 0 { 1 } else { 2 };
        for y in 0..p.h {
            for x in 0..p.w {
                let op = settings(x * d, y * d).sao[plane];
                if op.kind == 0 || f.pic.grid[(y * d / 4) * f.pic.cols + x * d / 4].loss {
                    continue;
                }
                let k = y * p.w + x;
                let v = src[k];
                let delta = if op.kind == 1 {
                    let cat = ((v >> (s.depth - 5)) as usize + 32 - op.start) & 31;
                    if cat >= 4 {
                        continue;
                    }
                    op.offset[cat]
                } else {
                    let (dx, dy) = [(1, 0), (0, 1), (1, 1), (-1, 1)][op.start];
                    if dx != 0 && (x == 0 || x + 1 == p.w) || dy != 0 && (y == 0 || y + 1 == p.h) {
                        continue;
                    }
                    let a = (dy * p.w as i32 + dx) as usize;
                    let at = |j: usize| settings(j % p.w * d, j / p.w * d);
                    if !across(at(k - a), at(k)) || !across(at(k), at(k + a)) {
                        continue;
                    }
                    match (v - src[k - a]).signum() + (v - src[k + a]).signum() {
                        -2 => op.offset[0],
                        -1 => op.offset[1],
                        1 => op.offset[2],
                        2 => op.offset[3],
                        _ => 0,
                    }
                };
                p.data[k] = (v + delta).clamp(0, max)
            }
        }
    }
}
