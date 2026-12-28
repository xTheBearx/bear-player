// AV1 7.11.2 directional prediction for lossless 4x4 transforms.
const SLOPE: [i32; 90] = [
    0, 0, 0, 1023, 0, 0, 547, 0, 0, 372, 0, 0, 0, 0, 273, 0, 0, 215, 0, 0, 178, 0, 0, 151, 0, 0,
    132, 0, 0, 116, 0, 0, 102, 0, 0, 0, 90, 0, 0, 80, 0, 0, 71, 0, 0, 64, 0, 0, 57, 0, 0, 51, 0, 0,
    45, 0, 0, 0, 40, 0, 0, 35, 0, 0, 31, 0, 0, 27, 0, 0, 23, 0, 0, 19, 0, 0, 15, 0, 0, 0, 0, 11, 0,
    0, 7, 0, 0, 3, 0, 0,
];
struct Edge {
    data: [i32; 17],
    up: bool,
    len: i32,
}
impl Edge {
    fn new(
        mut a: [i32; 9],
        n: usize,
        d: i32,
        enabled: bool,
        have: bool,
        smooth: bool,
        mid: i32,
    ) -> Self {
        let strength = if !enabled || !have {
            0
        } else if smooth && d >= 64 {
            5
        } else if d >= 56 || smooth && d >= 40 {
            4
        } else {
            0
        };
        if strength != 0 {
            let orig = a;
            for i in 1..=n {
                a[i] = (strength * (orig[i - 1] + orig[(i + 1).min(n)])
                    + (16 - strength * 2) * orig[i]
                    + 8)
                    >> 4;
            }
        }
        let up = enabled && d > 0 && d < 40;
        let mut data = [0; 17];
        if up {
            for i in 0..n {
                data[2 * i] = a[i];
                data[2 * i + 1] =
                    ((9 * (a[i] + a[i + 1]) - a[i.saturating_sub(1)] - a[(i + 2).min(n)] + 8) >> 4)
                        .clamp(0, 2 * mid - 1)
            }
            data[2 * n] = a[n];
        } else {
            data[..=n].copy_from_slice(&a[..=n])
        }
        Self {
            data,
            up,
            len: (n as i32) << up as i32,
        }
    }
    fn at(&self, idx: i32) -> i32 {
        let v = (idx + 64) << self.up as i32;
        let i = (v >> 6).clamp(0, self.len) as usize;
        let f = (v >> 1) & 31;
        (self.data[i] * (32 - f) + self.data[(i + 1).min(self.len as usize)] * f + 16) >> 5
    }
}
pub(super) fn predict(
    data: &[u16],
    x: usize,
    y: usize,
    w: usize,
    angle: i32,
    filter: bool,
    smooth: bool,
    done: &[bool],
    mid: i32,
) -> [i32; 16] {
    let start = y * w + x;
    let top = if y == 0 {
        mid - 1
    } else {
        data[start - w] as i32
    };
    let left = if x == 0 {
        mid + 1
    } else {
        data[start - 1] as i32
    };
    let corner = match (x, y) {
        (0, 0) => mid,
        (0, _) => top,
        (_, 0) => left,
        _ => data[start - w - 1] as i32,
    };
    let mut a = [corner; 9];
    let mut b = a;
    for i in 0..8 {
        a[i + 1] = if y == 0 {
            if x == 0 { mid - 1 } else { left }
        } else if x + i < w && done[(y / 4 - 1) * (w / 4) + (x + i) / 4] {
            data[start - w + i] as i32
        } else {
            a[i]
        };
        b[i + 1] = if x == 0 {
            if y == 0 { mid + 1 } else { top }
        } else if done.get((y + i) / 4 * (w / 4) + x / 4 - 1) == Some(&true) {
            data[start + i * w - 1] as i32
        } else {
            b[i]
        };
    }
    let a = Edge::new(
        a,
        if angle < 90 { 8 } else { 4 },
        (angle - 90).abs(),
        filter,
        y > 0,
        smooth,
        mid,
    );
    let b = Edge::new(
        b,
        if angle > 180 { 8 } else { 4 },
        (angle - 180).abs(),
        filter,
        x > 0,
        smooth,
        mid,
    );
    std::array::from_fn(|k| {
        let j = (k % 4) as i32;
        let i = (k / 4) as i32;
        match angle {
            90 => a.at(64 * j),
            180 => b.at(64 * i),
            1..=89 => a.at(64 * j + (i + 1) * SLOPE[angle as usize]),
            91..=179 => {
                let idx = j * 64 - (i + 1) * SLOPE[(180 - angle) as usize];
                if idx >= -64 {
                    a.at(idx)
                } else {
                    b.at(i * 64 - (j + 1) * SLOPE[(angle - 90) as usize])
                }
            }
            _ => b.at(i * 64 + (j + 1) * SLOPE[(270 - angle) as usize]),
        }
    })
}
