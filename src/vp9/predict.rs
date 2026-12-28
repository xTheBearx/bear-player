use super::*;
pub fn intra(p: &mut Plane, x: usize, y: usize, n: usize, mode: usize, right: bool, left: bool) {
    let mid = (p.max + 1) / 2;
    let stride = p.stride;
    let mut a = [(mid - 1); 66];
    let mut l = [(mid + 1); 66];
    let corner = if y == 0 {
        mid - 1
    } else if !left {
        mid + 1
    } else {
        p.data[(y - 1) * stride + x - 1] as i32
    };
    if y > 0 {
        let limit = if n == 4 && right { 8 } else { n };
        for i in 0..66 {
            a[i] = p.data[(y - 1) * stride + (x + i.min(limit - 1)).min(p.width - 1)] as i32
        }
    }
    if left {
        for i in 0..66 {
            l[i] = p.data[(y + i.min(n - 1)).min(p.height - 1) * stride + x - 1] as i32
        }
    }
    let mut sum = 0;
    let mut count = 0;
    for (v, ok) in [(&a, y > 0), (&l, left)] {
        if ok {
            sum += v[..n].iter().sum::<i32>();
            count += n as i32
        }
    }
    let dc = if count == 0 {
        mid
    } else {
        (sum + count / 2) / count
    };
    let edge = |k: i32| {
        if k == 0 {
            corner
        } else if k > 0 {
            a[k as usize - 1]
        } else {
            l[(-k) as usize - 1]
        }
    };
    let avg = |k| (edge(k) + edge(k + 1) + 1) >> 1;
    let blur = |k| (edge(k - 1) + 2 * edge(k) + edge(k + 1) + 2) >> 2;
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
            let val = match mode {
                0 => dc,
                1 => a[i],
                2 => l[j],
                3 if n == 4 && u + v == 6 => a[7],
                3 => blur(u + v + 2),
                4 => blur(u - v),
                5 => tilt(2 * u - v, 1),
                6 => tilt(2 * v - u, -1),
                7 if i % 2 == 0 => avg(-v - u / 2 - 2),
                7 => blur(-v - u / 2 - 2),
                8 if j % 2 == 0 => avg(u + v / 2 + 1),
                8 => blur(u + v / 2 + 2),
                _ => a[i] + l[j] - corner,
            };
            p.data[(y + j) * stride + x + i] = val.clamp(0, p.max) as u16
        }
    }
}
