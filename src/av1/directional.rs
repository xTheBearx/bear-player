// AV1 7.11.2 directional prediction for lossless and quantized transforms.
const SLOPE: [i32; 90] = [
    0, 0, 0, 1023, 0, 0, 547, 0, 0, 372, 0, 0, 0, 0, 273, 0, 0, 215, 0, 0, 178, 0, 0, 151, 0, 0,
    132, 0, 0, 116, 0, 0, 102, 0, 0, 0, 90, 0, 0, 80, 0, 0, 71, 0, 0, 64, 0, 0, 57, 0, 0, 51, 0, 0,
    45, 0, 0, 0, 40, 0, 0, 35, 0, 0, 31, 0, 0, 27, 0, 0, 23, 0, 0, 19, 0, 0, 15, 0, 0, 0, 0, 11, 0,
    0, 7, 0, 0, 3, 0, 0,
];
struct Edge<const N: usize> {
    data: [i32; N],
    up: bool,
    len: i32,
}
impl<const N: usize> Edge<N> {
    fn new<const M: usize>(
        mut a: [i32; M],
        n: usize,
        d: i32,
        enabled: bool,
        have: bool,
        smooth: bool,
        mid: i32,
        wh: usize,
        span: usize,
    ) -> Self {
        let strength = if !enabled || !have {
            0
        } else if smooth {
            match wh {
                0..=8 => usize::from(d >= 40) + usize::from(d >= 64),
                9..=16 => usize::from(d >= 20) + usize::from(d >= 48),
                17..=24 => 3 * usize::from(d >= 4),
                _ => 3,
            }
        } else {
            match wh {
                0..=8 => usize::from(d >= 56),
                9..=16 => usize::from(d >= 40),
                17..=24 => usize::from(d >= 8) + usize::from(d >= 16) + usize::from(d >= 32),
                25..=32 => 1 + usize::from(d >= 4) + usize::from(d >= 32),
                _ => 3,
            }
        };
        if strength != 0 {
            let kernel = [[0, 4, 8, 4, 0], [0, 5, 6, 5, 0], [2, 4, 4, 4, 2]][strength - 1];
            let src = a;
            for i in 1..=span {
                let sum = kernel
                    .iter()
                    .enumerate()
                    .map(|(j, w)| w * src[(i + j).saturating_sub(2).min(span)])
                    .sum::<i32>();
                a[i] = (sum + 8) >> 4;
            }
        }
        let up = enabled && d > 0 && d < 40 && wh <= if smooth { 8 } else { 16 };
        let mut data = [0; N];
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
    let a = Edge::<17>::new(
        a,
        if angle < 90 { 8 } else { 4 },
        (angle - 90).abs(),
        filter,
        y > 0,
        smooth,
        mid,
        8,
        if angle < 90 { 8 } else { 4 },
    );
    let b = Edge::<17>::new(
        b,
        if angle > 180 { 8 } else { 4 },
        (angle - 180).abs(),
        filter,
        x > 0,
        smooth,
        mid,
        8,
        if angle > 180 { 8 } else { 4 },
    );
    std::array::from_fn(|k| {
        let j = (k % 4) as i32;
        let i = (k / 4) as i32;
        project(&a, &b, angle, i, j)
    })
}
fn project<const N: usize>(a: &Edge<N>, b: &Edge<N>, angle: i32, i: i32, j: i32) -> i32 {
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
}

pub(super) fn large(
    data: &[u16],
    x: usize,
    y: usize,
    stride: usize,
    height: usize,
    w: usize,
    h: usize,
    angle: i32,
    filter: bool,
    smooth: bool,
    done: &[bool],
    mid: i32,
) -> Vec<i32> {
    let base = y * stride + x;
    let top = if y > 0 {
        data[base - stride] as i32
    } else {
        mid - 1
    };
    let left = if x > 0 {
        data[base - 1] as i32
    } else {
        mid + 1
    };
    let mut corner = match (x, y) {
        (0, 0) => mid,
        (0, _) => top,
        (_, 0) => left,
        _ => data[base - stride - 1] as i32,
    };
    let mut a = [0; 129];
    let mut b = [0; 129];
    let na = w + if angle < 90 { h } else { 0 };
    let nb = h + if angle > 180 { w } else { 0 };
    for i in 0..na {
        a[i + 1] = if y == 0 {
            if x == 0 { mid - 1 } else { left }
        } else if i < 2 * w
            && x + i < stride
            && (i < w || done[(y / 4 - 1) * stride.div_ceil(4) + (x + i) / 4])
        {
            data[base - stride + i] as i32
        } else {
            a[i]
        };
    }
    for i in 0..nb {
        b[i + 1] = if x == 0 {
            if y == 0 { mid + 1 } else { top }
        } else if i < 2 * h
            && y + i < height
            && (i < h || done[(y + i) / 4 * stride.div_ceil(4) + x / 4 - 1])
        {
            data[base + i * stride - 1] as i32
        } else {
            b[i]
        };
    }
    if filter && angle > 90 && angle < 180 && w + h >= 24 {
        corner = (5 * (a[1] + b[1]) + 6 * corner + 8) >> 4
    }
    a[0] = corner;
    b[0] = corner;
    let a = Edge::<129>::new(
        a,
        na,
        (angle - 90).abs(),
        filter,
        y != 0,
        smooth,
        mid,
        w + h,
        na - w + w.min(stride - x),
    );
    let b = Edge::<129>::new(
        b,
        nb,
        (angle - 180).abs(),
        filter,
        x != 0,
        smooth,
        mid,
        w + h,
        nb - h + h.min(height - y),
    );
    (0..w * h)
        .map(|i| project(&a, &b, angle, (i / w) as i32, (i % w) as i32))
        .collect()
}
