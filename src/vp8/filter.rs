use super::*;
pub(super) fn apply(
    p: &mut Plane,
    x: usize,
    y: usize,
    n: usize,
    m: &Mb,
    simple: bool,
    sharp: i32,
    key: bool,
) {
    let level = m.level;
    if level == 0 || simple && n == 8 {
        return;
    }
    let inner = if sharp == 0 {
        level
    } else {
        (level >> if sharp > 4 { 2 } else { 1 }).min(9 - sharp)
    }
    .max(1);
    let hev = if key {
        (level >= 15) as i32 + (level >= 40) as i32
    } else {
        (level >= 15) as i32 + (level >= 20) as i32 + (level >= 40) as i32
    };
    let clip = |n: i32| n.clamp(-128, 127);
    for (across, along, origin) in [(1, p.stride, x), (p.stride, 1, y)] {
        for i in (0..n).step_by(4) {
            if i == 0 && origin == 0 || i > 0 && !m.inner {
                continue;
            }
            let limit = inner + 2 * level + if i == 0 { 4 } else { 0 };
            for j in 0..n {
                let at = y * p.stride + x + i * across + j * along;
                let pos = |k: usize| at + k * across - 4 * across;
                let v: [i32; 8] = std::array::from_fn(|k| p.data[pos(k)] as i32);
                let diff = |k: usize| (v[k] - v[k + 1]).abs();
                if 2 * diff(3) + (v[2] - v[5]).abs() / 2 > limit
                    || !simple && (0..7).any(|k| k != 3 && diff(k) > inner)
                {
                    continue;
                }
                let high = simple || diff(2) > hev || diff(4) > hev;
                let delta =
                    clip((if high || i == 0 { clip(v[2] - v[5]) } else { 0 }) + 3 * (v[4] - v[3]));
                let mut add = |k: usize, d: i32| p.data[pos(k)] = predict::clip(v[k] + d);
                if i == 0 && !high {
                    for (k, f) in [27, 18, 9].into_iter().enumerate() {
                        let d = (f * delta + 63) >> 7;
                        add(3 - k, d);
                        add(4 + k, -d)
                    }
                } else {
                    let d = clip(delta + 4) >> 3;
                    add(3, clip(delta + 3) >> 3);
                    add(4, -d);
                    if !high {
                        let h = (d + 1) >> 1;
                        add(2, h);
                        add(5, -h)
                    }
                }
            }
        }
    }
}
