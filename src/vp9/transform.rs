// Integer butterfly transforms. Rotations in the sine transform retain
// their 14 extra bits until the corresponding pair has been combined.
const COS: [i64; 33] = [
    16384, 16364, 16305, 16207, 16069, 15893, 15679, 15426, 15137, 14811, 14449, 14053, 13623,
    13160, 12665, 12140, 11585, 11003, 10394, 9760, 9102, 8423, 7723, 7005, 6270, 5520, 4756, 3981,
    3196, 2404, 1606, 804, 0,
];
fn c(i: i32) -> i64 {
    let a = (i % 128).unsigned_abs().min(128 - (i % 128).unsigned_abs());
    if a <= 32 {
        COS[a as usize]
    } else {
        -COS[64 - a as usize]
    }
}
fn rev(x: usize, b: u32) -> usize {
    x.reverse_bits() >> (usize::BITS - b)
}
fn round(v: i64) -> i64 {
    (v + 8192) >> 14
}
fn rotate(t: &mut [i64], a: usize, b: usize, angle: i32, flip: bool, wide: bool) {
    let (x, y) = (t[a], t[b]);
    let (co, si) = (c(angle), c(32 - angle));
    let val = |n| if wide { n } else { round(n) };
    t[if flip { b } else { a }] = val(x * co - y * si);
    t[if flip { a } else { b }] = val(y * co + x * si);
}
fn mix(t: &mut [i64], a: usize, b: usize, wide: bool) {
    let (x, y) = (t[a], t[b]);
    (t[a], t[b]) = if wide {
        (round(x + y), round(x - y))
    } else {
        (x + y, x - y)
    }
}
fn dct(t: &mut [i64]) {
    let n = t.len();
    if n == 2 {
        rotate(t, 0, 1, 16, true, false);
        return;
    }
    let h = n / 2;
    let q = n / 4;
    let e = n / 8;
    dct(&mut t[..h]);
    for i in 0..q {
        rotate(t, h + i, n - 1 - i, 32 - rev(h + i, 5) as i32, false, false)
    }
    if n >= 8 {
        for p in (h..n).step_by(4) {
            mix(t, p, p + 1, false);
            mix(t, p + 3, p + 2, false)
        }
    }
    if n == 32 {
        for (a, b, angle) in [(30, 17, 28), (26, 21, 12), (22, 25, 84), (18, 29, 68)] {
            rotate(t, a, b, angle, true, false)
        }
        for p in (16..32).step_by(4) {
            for i in 0..2 {
                if p % 8 == 0 {
                    mix(t, p + i, p + 3 - i, false)
                } else {
                    mix(t, p + 3 - i, p + i, false)
                }
            }
        }
    }
    if n >= 16 {
        for i in 0..n / 16 {
            for j in 0..2 {
                let k = n / 16 + i;
                rotate(
                    t,
                    n - 1 - k - q * j,
                    h + k + q * j,
                    24 + 48 * j as i32,
                    true,
                    false,
                )
            }
        }
        for i in 0..e {
            mix(t, h + i, h + q - 1 - i, false);
            mix(t, n - 1 - i, h + q + i, false)
        }
    }
    for i in 0..e {
        rotate(t, n - e - 1 - i, h + e + i, 16, true, false)
    }
    for i in 0..h {
        mix(t, i, n - 1 - i, false)
    }
}
fn line(t: &mut [i64], sine: bool) {
    let n = t.len();
    let bits = n.ilog2();
    if !sine {
        for i in 0..n {
            let j = rev(i, bits);
            if i < j {
                t.swap(i, j)
            }
        }
        dct(t);
        return;
    }
    if n == 4 {
        let (a, b, c, d) = (t[0], t[1], t[2], t[3]);
        let u = 5283 * a + 15212 * c + 9929 * d;
        let v = 9929 * a - 5283 * c - 15212 * d;
        t.copy_from_slice(
            &[
                u + 13377 * b,
                v + 13377 * b,
                13377 * (a - c + d),
                u + v - 13377 * b,
            ]
            .map(round),
        );
        return;
    }
    let mut scratch = [0; 16];
    scratch[..n].copy_from_slice(t);
    for i in 0..n / 2 {
        t[2 * i] = scratch[n - 1 - 2 * i];
        t[2 * i + 1] = scratch[2 * i];
        rotate(
            t,
            2 * i,
            2 * i + 1,
            32 - ((4 * i + 1) * 16 / n) as i32,
            true,
            true,
        )
    }
    for i in 0..n / 2 {
        mix(t, i, i + n / 2, true)
    }
    if n == 16 {
        for i in 0..4 {
            rotate(t, 8 + i * 2, 9 + i * 2, 28 - 16 * i as i32, true, true)
        }
        for i in 0..4 {
            mix(t, 8 + i, 12 + i, true);
            mix(t, i, i + 4, false)
        }
    }
    for p in (0..n).step_by(8) {
        rotate(t, p + 4, p + 5, 24, true, true);
        rotate(t, p + 7, p + 6, 8, true, true);
        for i in 0..2 {
            mix(t, p + 4 + i, p + 6 + i, true);
            mix(t, p + i, p + 2 + i, false)
        }
    }
    for i in 0..n / 4 {
        if n == 8 {
            rotate(t, 2 + 4 * i, 3 + 4 * i, 16, true, false)
        } else {
            rotate(
                t,
                2 + 4 * i,
                3 + 4 * i,
                if i == 0 || i == 3 { 48 } else { 112 },
                false,
                false,
            )
        }
    }
    scratch[..n].copy_from_slice(t);
    for (i, x) in t.iter_mut().enumerate() {
        let v = scratch[rev(i ^ (i >> 1), bits)];
        *x = if n == 8 && i % 2 != 0 || n == 16 && matches!(i, 1 | 3 | 13 | 15) {
            -v
        } else {
            v
        }
    }
}
pub fn inverse(data: &mut [i32], n: usize, ty: usize, lossless: bool) {
    let mut a = [0i64; 32];
    for col in [false, true] {
        for j in 0..n {
            let pos = |i| if col { i * n + j } else { j * n + i };
            for i in 0..n {
                a[i] = data[pos(i)] as i64
            }
            if lossless {
                if !col {
                    for v in &mut a[..4] {
                        *v >>= 2
                    }
                }
                let x = a[0] + a[1];
                let y = a[2] - a[3];
                let z = (x - y) >> 1;
                let b = z - a[3];
                let c = z - a[1];
                a[..4].copy_from_slice(&[x - b, b, c, y + c])
            } else {
                line(&mut a[..n], if col { ty & 1 != 0 } else { ty & 2 != 0 })
            }
            for i in 0..n {
                let shift = if col && !lossless {
                    (n.ilog2() + 2).min(6)
                } else {
                    0
                };
                data[pos(i)] = ((a[i] + ((1 << shift) >> 1)) >> shift) as i32
            }
        }
    }
}
