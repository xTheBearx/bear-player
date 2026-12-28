use super::*;
pub(super) fn clip(n: i32) -> u8 {
    n.clamp(0, 255) as u8
}
pub(super) fn intra(p: &mut Plane, x: usize, y: usize, n: usize, mode: usize) {
    let stride = p.stride;
    let val = |x: usize, y: usize| p.data[y * stride + x] as i32;
    let corner = if y == 0 {
        127
    } else if x == 0 {
        129
    } else {
        val(x - 1, y - 1)
    };
    let mut a = [127; 16];
    let mut l = [129; 16];
    if y > 0 {
        for (i, v) in a.iter_mut().take(n.max(8)).enumerate() {
            let row = if n == 4 && x % 16 == 12 && i >= 4 {
                y / 16 * 16
            } else {
                y
            };
            if row > 0 {
                *v = val((x + i).min(stride - 1), row - 1)
            }
        }
    }
    if x > 0 {
        for (i, v) in l.iter_mut().take(n).enumerate() {
            *v = val(x - 1, y + i)
        }
    }
    let mut sum = 0;
    let mut den = 0;
    for (values, available) in [(&a, y > 0), (&l, x > 0)] {
        if n == 4 || available {
            sum += values[..n].iter().sum::<i32>();
            den += n as i32
        }
    }
    let dc = if den > 0 { (sum + den / 2) / den } else { 128 };
    let edge = |i: i32| {
        if i == 0 {
            corner
        } else if i > 0 {
            a[(i - 1).min(7) as usize]
        } else {
            l[(-i - 1).min(3) as usize]
        }
    };
    let avg = |i| (edge(i) + edge(i + 1) + 1) >> 1;
    let blur = |i| (edge(i - 1) + 2 * edge(i) + edge(i + 1) + 2) >> 2;
    let tilt = |z: i32, s: i32| {
        if z < 0 {
            blur(s * (z + 1))
        } else if z % 2 == 1 {
            blur(s * ((z + 1) / 2))
        } else if s > 0 {
            avg(z / 2)
        } else {
            avg(-z / 2 - 1)
        }
    };
    for j in 0..n {
        for i in 0..n {
            let (u, v) = (i as i32, j as i32);
            let prediction = match mode {
                0 => dc,
                1 => l[j] + a[i] - corner,
                2 if n > 4 => a[i],
                3 if n > 4 => l[j],
                2 => blur(u + 1),
                3 => blur(-v - 1),
                4 => blur(u + v + 2),
                5 => blur(u - v),
                6 => tilt(2 * u - v, 1),
                7 if i == 3 && j >= 2 => blur(v + 4),
                7 if j % 2 == 0 => avg(u + v / 2 + 1),
                7 => blur(u + v / 2 + 2),
                8 => tilt(2 * v - u, -1),
                _ if i % 2 == 0 => avg(-v - u / 2 - 2),
                _ => blur(-v - u / 2 - 2),
            };
            p.data[(y + j) * stride + x + i] = clip(prediction);
        }
    }
}
