use super::*;
fn edge(p: &mut Plane, base: usize, step: usize, size: usize, level: i32, sharp: i32) {
    let inner = if sharp == 0 {
        level
    } else {
        (level >> if sharp > 4 { 2 } else { 1 }).min(9 - sharp)
    }
    .max(1);
    let scale = (p.max + 1) / 256;
    let inner = inner * scale;
    let pos = |offset: i32| {
        base.checked_add_signed(offset as isize * step as isize)
            .unwrap()
    };
    let get = |k| p.data[pos(k)] as i32;
    let diff = |a: i32, b: i32| (get(a) - get(b)).abs();
    if diff(-1, 0) * 2 + diff(-2, 1) / 2 > 2 * (level + 2) * scale + inner
        || (1..4).any(|i| diff(i - 1, i) > inner || diff(-i - 1, -i) > inner)
    {
        return;
    }
    let flat = |n: i32| (1..n).all(|i| diff(i, 0) <= scale && diff(-i - 1, -1) <= scale);
    if size > 4 && flat(4) {
        let n = if size >= 16 && flat(8) { 7 } else { 3 };
        let mut values = [0; 14];
        for i in -n..n {
            let sum = get(i) + (-n..=n).map(|k| get((k + i).clamp(-n - 1, n))).sum::<i32>();
            values[(i + n) as usize] = ((sum + n + 1) / (2 * n + 2)) as u16
        }
        for i in -n..n {
            p.data[pos(i)] = values[(i + n) as usize]
        }
    } else {
        let high = diff(-1, -2) > level / 16 * scale || diff(0, 1) > level / 16 * scale;
        let clip = |n: i32| n.clamp(-128 * scale, 128 * scale - 1);
        let d = clip(3 * (get(0) - get(-1)) + if high { clip(get(-2) - get(1)) } else { 0 });
        let f = clip(d + 4) >> 3;
        let mut add =
            |k, v: i32| p.data[pos(k)] = (p.data[pos(k)] as i32 + v).clamp(0, p.max) as u16;
        add(-1, clip(d + 3) >> 3);
        add(0, -f);
        if !high {
            let v = (f + 1) >> 1;
            add(-2, v);
            add(1, -v)
        }
    }
}
pub fn apply(pic: &mut Picture, h: &Header) {
    if h.level == 0 {
        return;
    }
    for (i, p) in pic.planes.iter_mut().enumerate() {
        let (dx, dy) = pic.chroma.factors(i);
        for sy in (0..p.height).step_by(64 / dy) {
            for sx in (0..p.width).step_by(64 / dx) {
                for horizontal in [false, true] {
                    for y in (sy..p.height.min(sy + 64 / dy)).step_by(4) {
                        for x in (sx..p.width.min(sx + 64 / dx)).step_by(4) {
                            let cell = pic.cells[(y / 8 * dy) * pic.cols + x / 8 * dx];
                            let level = (h.levels[cell.seg]
                                + (h.adjust[cell.reference]
                                    + if cell.reference > 0 {
                                        h.adjust[4 + usize::from(cell.motion != 2)]
                                    } else {
                                        0
                                    })
                                    * (1 + h.level / 32))
                                .clamp(0, 63);
                            let d = if horizontal { dy } else { dx };
                            let tx = (4 << cell.tx)
                                .min(cell.w.max(8) / dx)
                                .min(cell.h.max(8) / dy);
                            let (coord, limit, step, along) = if horizontal {
                                (y, p.height, p.stride, 1)
                            } else {
                                (x, p.width, 1, p.stride)
                            };
                            if level == 0
                                || coord == 0
                                || coord % tx != 0
                                || cell.reference > 0
                                    && cell.skip
                                    && coord
                                        % ((if horizontal { cell.h } else { cell.w }).max(8 * d)
                                            / d)
                                        != 0
                            {
                                continue;
                            }
                            let size =
                                if tx == 4 && coord % 32 == 0 || limit - coord < 8 && tx >= 16 {
                                    8
                                } else {
                                    tx
                                };
                            for j in 0..4 {
                                edge(p, y * p.stride + x + along * j, step, size, level, h.sharp)
                            }
                        }
                    }
                }
            }
        }
    }
}
