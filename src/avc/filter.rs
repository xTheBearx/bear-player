use super::Plane;
// H.264 tables 8-16 and 8-17.
const ALPHA: [i32; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 5, 6, 7, 8, 9, 10, 12, 13, 15, 17, 20,
    22, 25, 28, 32, 36, 40, 45, 50, 56, 63, 71, 80, 90, 101, 113, 127, 144, 162, 182, 203, 226,
    255, 255,
];
const BETA: [i32; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 6, 6, 7, 7, 8, 8,
    9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15, 16, 16, 17, 17, 18, 18,
];
const TC0: [[i32; 4]; 52] = [
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 1],
    [-1, 0, 0, 1],
    [-1, 0, 0, 1],
    [-1, 0, 0, 1],
    [-1, 0, 1, 1],
    [-1, 0, 1, 1],
    [-1, 1, 1, 1],
    [-1, 1, 1, 1],
    [-1, 1, 1, 1],
    [-1, 1, 1, 1],
    [-1, 1, 1, 2],
    [-1, 1, 1, 2],
    [-1, 1, 1, 2],
    [-1, 1, 1, 2],
    [-1, 1, 2, 3],
    [-1, 1, 2, 3],
    [-1, 2, 2, 3],
    [-1, 2, 2, 4],
    [-1, 2, 3, 4],
    [-1, 2, 3, 4],
    [-1, 3, 3, 5],
    [-1, 3, 4, 6],
    [-1, 3, 4, 6],
    [-1, 4, 5, 7],
    [-1, 4, 5, 8],
    [-1, 4, 6, 9],
    [-1, 5, 7, 10],
    [-1, 6, 8, 11],
    [-1, 6, 8, 13],
    [-1, 7, 10, 14],
    [-1, 8, 11, 16],
    [-1, 9, 12, 18],
    [-1, 10, 13, 20],
    [-1, 11, 15, 23],
    [-1, 13, 17, 25],
];
fn edge(pl: &mut Plane, pos: usize, stride: usize, bs: usize, a: usize, b: usize, chroma: bool) {
    let v = |i: usize| pl.data[pos + i * stride - 4 * stride] as i32;
    let [s, r, p, t, u, q, w, z] = std::array::from_fn(v);
    let scale = (pl.max + 1) / 256;
    let (alpha, beta) = (ALPHA[a] * scale, BETA[b] * scale);
    if (t - u).abs() >= alpha || (p - t).abs() >= beta || (q - u).abs() >= beta {
        return;
    }
    let mut set =
        |i: usize, n: i32| pl.data[pos + i * stride - 4 * stride] = n.clamp(0, pl.max) as u16;
    let ap = (r - t).abs() < beta;
    let aq = (w - u).abs() < beta;
    if bs == 4 {
        let strong = !chroma && (t - u).abs() < (alpha / 4 + 2);
        if strong && ap {
            set(3, (r + 2 * p + 2 * t + 2 * u + q + 4) / 8);
            set(2, (r + p + t + u + 2) / 4);
            set(1, (2 * s + 3 * r + p + t + u + 4) / 8)
        } else {
            set(3, (2 * p + t + q + 2) / 4)
        }
        if strong && aq {
            set(4, (w + 2 * q + 2 * u + 2 * t + p + 4) / 8);
            set(5, (w + q + u + t + 2) / 4);
            set(6, (2 * z + 3 * w + q + u + t + 4) / 8)
        } else {
            set(4, (2 * q + u + p + 2) / 4)
        }
    } else {
        let tc = TC0[a][bs] * scale;
        let lim = tc + if chroma { 1 } else { ap as i32 + aq as i32 };
        let d = ((4 * (u - t) + p - q + 4) >> 3).clamp(-lim, lim);
        set(3, t + d);
        set(4, u - d);
        if !chroma {
            let mid = (t + u + 1) / 2;
            if ap {
                set(2, p + ((r + mid - 2 * p) >> 1).clamp(-tc, tc))
            }
            if aq {
                set(5, q + ((w + mid - 2 * q) >> 1).clamp(-tc, tc))
            }
        }
    }
}
pub fn deblock(
    planes: &mut [Plane; 3],
    qps: &[[usize; 2]],
    mv: &[Option<(usize, [i32; 2])>],
    offset: [i32; 2],
    large: &[bool],
    bi: Option<&super::bidir::Motion>,
    boundaries: &[usize],
    field: bool,
) {
    let cols = planes[0].w / 16;
    for addr in 0..qps.len() {
        let mb = if planes[0].mbaff {
            addr / (2 * cols) * 2 * cols + addr / 2 % cols + addr % 2 * cols
        } else {
            addr
        };
        let (mx, my) = (mb % cols, mb / cols);
        for vertical in [true, false] {
            for e in 0..4 {
                if e == 0 && if vertical { mx == 0 } else { my == 0 } {
                    continue;
                }
                let prev = if e != 0 {
                    mb
                } else if vertical {
                    mb - 1
                } else {
                    mb - cols
                };
                if e == 0
                    && boundaries.partition_point(|&x| x <= mb)
                        != boundaries.partition_point(|&x| x <= prev)
                {
                    continue;
                }
                for k in 0..4 {
                    let (x, y) = if vertical { (e, k) } else { (k, e) };
                    let counts = &planes[0].counts;
                    let idx = planes[0].index(mx * 16 + x * 4, my * 16 + y * 4);
                    let other = idx - if vertical { 1 } else { cols * 4 };
                    let bs = if let Some(m) = bi {
                        let intra = |i: usize| m.v[0][i].is_none() && m.v[1][i].is_none();
                        if intra(idx) || intra(other) {
                            if e == 0 && (vertical || !field) { 4 } else { 3 }
                        } else if counts[idx] + counts[other] > 0 {
                            2
                        } else {
                            usize::from(m.v.iter().any(|v| match (v[idx], v[other]) {
                                (Some((i, a)), Some((j, b))) => {
                                    i != j
                                        || (a[0] - b[0]).abs() >= 4
                                        || (a[1] - b[1]).abs() >= if field { 2 } else { 4 }
                                }
                                (None, None) => false,
                                _ => true,
                            }))
                        }
                    } else {
                        match (mv[idx], mv[idx - if vertical { 1 } else { cols * 4 }]) {
                            (Some((ia, a)), Some((ib, b))) => {
                                if counts[idx] + counts[idx - if vertical { 1 } else { cols * 4 }]
                                    > 0
                                {
                                    2
                                } else if ia != ib
                                    || (a[0] - b[0]).abs() >= 4
                                    || (a[1] - b[1]).abs() >= if field { 2 } else { 4 }
                                {
                                    1
                                } else {
                                    0
                                }
                            }
                            _ => {
                                if e == 0 && (vertical || !field) {
                                    4
                                } else {
                                    3
                                }
                            }
                        }
                    };
                    if bs == 0 {
                        continue;
                    }
                    for (j, pl) in planes.iter_mut().enumerate() {
                        if (j != 0 || large[mb]) && e % 2 != 0 {
                            continue;
                        }
                        let c = usize::from(j != 0);
                        let step = 4 >> c;
                        let q = ((qps[mb][c] + qps[prev][c] + 1) / 2) as i32
                            - 6 * ((pl.max + 1).ilog2() as i32 - 8);
                        let [a, b] = offset.map(|v| (q + v).clamp(0, 51) as usize);
                        let pos = ((my * 4 + y) * pl.w + mx * 4 + x) * step;
                        for i in 0..step {
                            edge(
                                pl,
                                pos + i * if vertical { pl.w } else { 1 },
                                if vertical { 1 } else { pl.w },
                                bs,
                                a,
                                b,
                                c != 0,
                            )
                        }
                    }
                }
            }
        }
    }
}

// Filtering runs in pair order after fields have been woven. At a mixed
// horizontal boundary the frame side needs one pass per field parity.
pub fn pairs(
    planes: &mut [Plane; 3],
    qps: &[[usize; 2]],
    offset: [i32; 2],
    large: &[bool],
    flags: &[bool],
    mv: &[super::bidir::Vector],
    bi: Option<&super::bidir::Motion>,
    boundaries: &[usize],
) {
    let counts = planes[0].counts.clone();
    let cols = planes[0].w / 16;
    for addr in 0..qps.len() {
        let pair = addr / 2;
        let parity = addr % 2;
        let field = flags[pair];
        let mx = pair % cols;
        let row = pair / cols;
        let mb = (2 * row + parity) * cols + mx;
        for vertical in [true, false] {
            for e in 0..4 {
                if e == 0
                    && if vertical {
                        mx == 0
                    } else {
                        row == 0 && (field || parity == 0)
                    }
                {
                    continue;
                }
                let external = !vertical && e == 0 && (field || parity == 0);
                if external && boundaries.contains(&(row * 2 * cols)) {
                    continue;
                }
                let above = external && flags[pair - cols];
                let double = above && !field;
                for (j, pl) in planes.iter_mut().enumerate() {
                    if (j != 0 || large[mb]) && e % 2 != 0 {
                        continue;
                    }
                    let c = usize::from(j != 0);
                    let n = 16 >> c;
                    let x = mx * n;
                    let y = row * 2 * n + if field { parity } else { parity * n };
                    let stride = if field { 2 } else { 1 };
                    for pass in 0..=usize::from(double) {
                        for i in 0..n {
                            let prev = if e != 0 {
                                mb
                            } else if vertical {
                                let side = if flags[pair - 1] != field {
                                    if field { i / (n / 2) } else { i % 2 }
                                } else {
                                    parity
                                };
                                row * 2 * cols + mx - 1 + side * cols
                            } else if above {
                                (row * 2 - 2 + if double { pass } else { parity }) * cols + mx
                            } else if field {
                                (row * 2 - 1) * cols + mx
                            } else {
                                mb - cols
                            };
                            let q = ((qps[mb][c] + qps[prev][c] + 1) / 2) as i32
                                - 6 * ((pl.max + 1).ilog2() as i32 - 8);
                            let [a, b] = offset.map(|v| (q + v).clamp(0, 51) as usize);
                            let bs = if e != 0 || !vertical && (field || above) {
                                3
                            } else {
                                4
                            };
                            let k = i * 4 / n;
                            let block = |m: usize, x: usize, y: usize| {
                                (m / cols * 4 + y) * 4 * cols + m % cols * 4 + x
                            };
                            let idx = if vertical {
                                block(mb, e, k)
                            } else {
                                block(mb, k, e)
                            };
                            let mixed = e == 0
                                && if vertical {
                                    flags[pair - 1] != field
                                } else {
                                    external && above != field
                                };
                            let pk = if !mixed {
                                k
                            } else if field {
                                (i * 8 / n) % 4
                            } else {
                                parity * 2 + k / 2
                            };
                            let other = if vertical {
                                block(prev, (e + 3) % 4, pk)
                            } else {
                                block(prev, k, (e + 3) % 4)
                            };
                            let bs = if let Some(m) = bi {
                                if [idx, other]
                                    .into_iter()
                                    .any(|k| m.v.iter().all(|list| list[k].is_none()))
                                {
                                    bs
                                } else if counts[idx] + counts[other] > 0 {
                                    2
                                } else {
                                    usize::from(
                                        mixed
                                            || m.v.iter().any(|list| {
                                                match (list[idx], list[other]) {
                                                    (Some((a, v)), Some((b, w))) => {
                                                        a != b
                                                            || (v[0] - w[0]).abs() >= 4
                                                            || (v[1] - w[1]).abs()
                                                                >= if field { 2 } else { 4 }
                                                    }
                                                    (None, None) => false,
                                                    _ => true,
                                                }
                                            }),
                                    )
                                }
                            } else if let (Some((a, v)), Some((b, w))) = (mv[idx], mv[other]) {
                                if counts[idx] + counts[other] > 0 {
                                    2
                                } else {
                                    usize::from(
                                        mixed
                                            || a != b
                                            || (v[0] - w[0]).abs() >= 4
                                            || (v[1] - w[1]).abs() >= if field { 2 } else { 4 },
                                    )
                                }
                            } else {
                                bs
                            };
                            if bs == 0 {
                                continue;
                            }
                            let (pos, step) = if vertical {
                                ((y + i * stride) * pl.w + x + e * n / 4, 1)
                            } else {
                                (
                                    (y + pass + e * n / 4 * stride) * pl.w + x + i,
                                    pl.w * if double { 2 } else { stride },
                                )
                            };
                            edge(pl, pos, step, bs, a, b, c != 0)
                        }
                    }
                }
            }
        }
    }
}
