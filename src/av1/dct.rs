//! AV1 §7.13 integer inverse DCT. After bit reversal, each successive
//! half contains the odd frequencies of the next larger transform.
const COS: [i64; 65] = [
    4096, 4095, 4091, 4085, 4076, 4065, 4052, 4036, 4017, 3996, 3973, 3948, 3920, 3889, 3857, 3822,
    3784, 3745, 3703, 3659, 3612, 3564, 3513, 3461, 3406, 3349, 3290, 3229, 3166, 3102, 3035, 2967,
    2896, 2824, 2751, 2675, 2598, 2520, 2440, 2359, 2276, 2191, 2106, 2019, 1931, 1842, 1751, 1660,
    1567, 1474, 1380, 1285, 1189, 1092, 995, 897, 799, 700, 601, 501, 401, 301, 201, 101, 0,
];

fn rotate(t: &mut [i32], a: usize, b: usize, angle: usize, flip: bool) {
    let c = if angle > 64 {
        -COS[128 - angle]
    } else {
        COS[angle]
    };
    let s = COS[angle.abs_diff(64)];
    let (x, y) = (i64::from(t[a]), i64::from(t[b]));
    let lo = ((x * c - y * s + 2048) >> 12) as i32;
    let hi = ((x * s + y * c + 2048) >> 12) as i32;
    (t[a], t[b]) = if flip { (hi, lo) } else { (lo, hi) };
}
fn merge(t: &mut [i32], flip: bool, lim: i32) {
    for a in 0..t.len() / 2 {
        let b = t.len() - 1 - a;
        let (a, b) = if flip { (b, a) } else { (a, b) };
        let (x, y) = (t[a], t[b]);
        t[a] = (x + y).clamp(-lim, lim - 1);
        t[b] = (x - y).clamp(-lim, lim - 1);
    }
}
fn reverse(i: usize, len: usize) -> usize {
    (i as u8).reverse_bits() as usize * len / 256
}
fn inverse(t: &mut [i32], limit: i32) {
    for i in 0..t.len() {
        let j = reverse(i, t.len());
        if i < j {
            t.swap(i, j)
        }
    }
    rotate(t, 0, 1, 32, true);
    let mut m = 2;
    while m < t.len() {
        let odd = &mut t[m..2 * m];
        for i in 0..m / 2 {
            let angle = 64 - (32 / m) * (1 + 4 * reverse(i, m / 2));
            rotate(odd, i, m - 1 - i, angle, false);
        }
        let mut k = 2;
        while k < m {
            for (j, group) in odd.chunks_exact_mut(k).enumerate() {
                merge(group, j % 2 != 0, limit);
            }
            for i in 0..m / 4 {
                let a = i / k;
                let j = i % k;
                let p = 2 * k * a + k / 2 + j;
                let angle =
                    64 - (64 * k / m) * (1 + 4 * reverse(a, m / (4 * k))) + 64 * (j / (k / 2));
                rotate(odd, m - 1 - p, p, angle, true);
            }
            k *= 2;
        }
        merge(&mut t[..2 * m], false, limit);
        m *= 2;
    }
}
fn identity(t: &mut [i32]) {
    let scale = match t.len() {
        4 => 5793,
        8 => 8192,
        16 => 11586,
        _ => 16384,
    };
    for x in t {
        *x = ((i64::from(*x) * scale + 2048) >> 12) as i32;
    }
}
pub(super) fn transform(t: &mut [i32], w: usize, h: usize, depth: usize, kind: usize) {
    let limit = 1 << (depth + 5).max(15);
    let shift = if w.max(h) == 4 * w.min(h) {
        if w.min(h) == 4 { 1 } else { 2 }
    } else if w.min(h) == 4 {
        0
    } else if w == h && w >= 16 {
        2
    } else {
        1
    };
    for row in t.chunks_exact_mut(w).take(32) {
        if row.iter().all(|&v| v == 0) {
            continue;
        }
        if w.max(h) == 2 * w.min(h) {
            for v in row.iter_mut() {
                *v = (*v * 2896 + 2048) >> 12;
            }
        }
        if matches!(kind, 4 | 5 | 7 | 9) {
            identity(row)
        } else if matches!(kind, 2 | 3 | 8 | 10 | 12..=15) {
            adst(row, 1 << (depth + 7));
        } else {
            inverse(row, 1 << (depth + 7));
        }
        if matches!(kind, 10 | 12 | 13 | 14) {
            row.reverse()
        }
        for v in row {
            *v = ((*v + ((1 << shift) >> 1)) >> shift).clamp(-limit, limit - 1)
        }
    }
    let mut col = [0; 64];
    for x in 0..w {
        for i in 0..h {
            col[i] = t[i * w + x]
        }
        if matches!(kind, 4 | 6 | 8 | 10) {
            identity(&mut col[..h])
        } else if matches!(kind, 1 | 3 | 7 | 9 | 11 | 13..=15) {
            adst(&mut col[..h], limit);
        } else {
            inverse(&mut col[..h], limit);
        }
        for i in 0..h {
            let y = if matches!(kind, 9 | 11 | 13 | 15) {
                h - 1 - i
            } else {
                i
            };
            t[y * w + x] = (col[i] + 8) >> 4
        }
    }
}

// The asymmetric sine transform uses alternating endpoint samples and
// emits the final butterflies in bit-reversed Gray code order.
fn adst(t: &mut [i32], limit: i32) {
    let n = t.len();
    if n == 4 {
        let [x, y, z, w] = [t[0], t[1], t[2], t[3]].map(i64::from);
        let a = 1321 * x + 3803 * z + 2482 * w;
        let b = 2482 * x - 1321 * z - 3803 * w;
        let c = 3344 * y;
        t.copy_from_slice(
            &[a + c, b + c, 3344 * (x - z + w), a + b - c].map(|v| ((v + 2048) >> 12) as i32),
        );
        return;
    }
    debug_assert!(matches!(n, 8 | 16));
    let mut buf = [0; 16];
    let a = &mut buf[..n];
    for i in 0..n / 2 {
        a[2 * i] = t[n - 1 - 2 * i];
        a[2 * i + 1] = t[2 * i];
        rotate(a, 2 * i, 2 * i + 1, 64 - (32 + 128 * i) / n, true);
    }
    for half in [8, 4, 2] {
        for chunk in a.chunks_exact_mut(half * 2) {
            let (lo, hi) = chunk.split_at_mut(half);
            for i in 0..half {
                let (x, y) = (lo[i], hi[i]);
                lo[i] = (x + y).clamp(-limit, limit - 1);
                hi[i] = (x - y).clamp(-limit, limit - 1);
            }
            match half {
                8 => {
                    for i in 0..2 {
                        rotate(hi, 2 * i, 2 * i + 1, 56 - 32 * i, true);
                        rotate(hi, 5 + 2 * i, 4 + 2 * i, 8 + 32 * i, true);
                    }
                }
                4 => {
                    rotate(hi, 0, 1, 48, true);
                    rotate(hi, 3, 2, 16, true);
                }
                _ => rotate(hi, 0, 1, 32, true),
            }
        }
    }
    for i in 0..n {
        let v = a[reverse(i ^ (i >> 1), n)];
        t[i] = if i % 2 == 0 { v } else { -v };
    }
}
