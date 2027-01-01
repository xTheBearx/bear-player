//! RFC 6716 section 4.2. Decode SILK pulse counts and spectral parameters.
use super::{Range, tables::*};

type Pulse = (usize, usize, [i32; 16]);

impl Range<'_> {
    fn shell(&mut self, x: &mut [i32], n: usize, level: usize) {
        if n == 0 {
            return;
        }
        if x.len() == 1 {
            x[0] = n as i32;
            return;
        }
        let a = self.read(SPLIT[level * 16 + n - 1]);
        let (l, r) = x.split_at_mut(x.len() / 2);
        self.shell(l, a, level + 1);
        self.shell(r, n - a, level + 1)
    }
    fn pulses(&mut self, kind: usize, len: usize) -> Vec<Pulse> {
        let rate = self.read(RATE[usize::from(kind >= 4)]);
        let mut blocks = Vec::new();
        for _ in 0..len.div_ceil(16) {
            let mut n = self.read(PULSE[rate]);
            let mut bits = 0;
            while n == 17 {
                bits += 1;
                n = self.read(PULSE[if bits == 10 { 10 } else { 9 }]);
            }
            blocks.push((n, bits, [0; 16]));
        }
        for (n, _, x) in &mut blocks {
            self.shell(x, *n, 0)
        }
        for (_, bits, x) in &mut blocks {
            for a in x {
                for _ in 0..*bits {
                    *a = *a * 2 + self.read(&[136, 120]) as i32;
                }
            }
        }
        blocks
    }

    pub(super) fn excitation(&mut self, kind: usize, len: usize) -> Vec<f64> {
        let mut seed = self.read(&[64; 4]) as u32;
        let blocks = self.pulses(kind, len);
        let mut e = vec![];
        for (n, _, x) in blocks {
            for mut a in x {
                if a != 0 && self.read(SIGN[kind * 7 + n.min(6)]) == 0 {
                    a = -a
                }
                let offset = [25, 60, 25, 60, 8, 25][kind];
                let v = (a * 256 - a.signum() * 20 + offset) as f64 / 8388608.;
                seed = seed.wrapping_mul(196314165).wrapping_add(907633515);
                e.push(if seed >> 31 != 0 { -v } else { v });
                seed = seed.wrapping_add(a as u32);
            }
        }
        e
    }

    pub(super) fn lsf(&mut self, wb: usize, voiced: bool) -> Vec<i32> {
        let index = wb * 32 + self.read(LSF[2 * wb + voiced as usize]);
        let mut v = vec![];
        for &pdf in SELECT[index] {
            let mut a = self.read(SECOND[pdf as usize]) as i32 - 4;
            if a.abs() == 4 {
                a += a.signum() * self.read(EXT[0]) as i32
            }
            v.push(a);
        }
        reconstruct(&mut v, index, wb);
        stabilize(&mut v, MIN[wb]);
        v
    }
}

fn reconstruct(v: &mut [i32], index: usize, wb: usize) {
    let book = BOOK[index];
    let d = book.len();
    let mut res = 0;
    for k in (0..d).rev() {
        let a = v[k];
        let pred = if k + 1 == d {
            0
        } else {
            PRED[WEIGHT[index][k] as usize][k]
        };
        let adjust = (a * 1024 - a.signum() * 102) * [11796, 9830][wb];
        res = ((res * pred) >> 8) + (adjust >> 16);
        let lo = if k == 0 { 0 } else { book[k - 1] };
        let hi = book.get(k + 1).copied().unwrap_or(256);
        let square = (1024 / (book[k] - lo) + 1024 / (hi - book[k])) << 16;
        let i = 32 - square.leading_zeros();
        let f = (square >> (i - 8)) & 127;
        let y = if i & 1 != 0 { 32768 } else { 46214 } >> ((32 - i) / 2);
        let w = y + ((213 * f * y) >> 16);
        v[k] = (book[k] * 128 + res * 16384 / w).clamp(0, 32767);
    }
}

fn closest(v: &[i32], min: &[i32]) -> (usize, i32) {
    (0..=v.len())
        .map(|i| {
            let next = v.get(i).copied().unwrap_or(32768);
            let last = if i == 0 { 0 } else { v[i - 1] };
            (i, next - last - min[i])
        })
        .min_by_key(|p| p.1)
        .unwrap()
}

fn stabilize(v: &mut [i32], min: &[i32]) {
    let d = v.len();
    for _ in 0..20 {
        let (k, gap) = closest(v, min);
        if gap >= 0 {
            return;
        }
        if k == 0 {
            v[0] = min[0]
        } else if k == d {
            v[d - 1] = 32768 - min[d]
        } else {
            let half = min[k] / 2;
            let mid = ((v[k] + v[k - 1] + 1) / 2).clamp(
                min[..k].iter().sum::<i32>() + half,
                32768 - min[k + 1..].iter().sum::<i32>() - half,
            );
            v[k - 1] = mid - half;
            v[k] = v[k - 1] + min[k];
        }
    }
    enforce_spacing(v, min);
}

fn enforce_spacing(v: &mut [i32], min: &[i32]) {
    let d = v.len();
    v.sort_unstable();
    let mut a = 0;
    for k in 0..d {
        a = v[k].max(a + min[k]);
        v[k] = a
    }
    a = 32768;
    for k in (0..d).rev() {
        a = v[k].min(a - min[k + 1]);
        v[k] = a
    }
}

pub(super) fn lpc(v: &[i32]) -> Vec<f64> {
    let d = v.len();
    let mut c = vec![0i64; d];
    for (&n, &k) in v.iter().zip(ORDER[usize::from(d == 16)]) {
        let i = (n >> 8) as usize;
        let f = n & 255;
        let mix = COS[0][i] * (256 - f) + COS[0][i + 1] * f;
        c[k as usize] = ((mix + 4) >> 3) as i64;
    }
    let poly = |start| {
        let mut p = vec![65536i64];
        for &a in c.iter().skip(start).step_by(2) {
            let mut b = vec![0; p.len() + 2];
            for (j, &x) in p.iter().enumerate() {
                b[j] += x;
                b[j + 1] -= (a * x + 32768) >> 16;
                b[j + 2] += x
            }
            p = b;
        }
        p
    };
    let p = poly(0);
    let q = poly(1);
    (0..d)
        .map(|k| ((q[k] - q[k + 1] - p[k] - p[k + 1] + 16) >> 5) as f64 / 4096.)
        .collect()
}
