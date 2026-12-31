// Modified discrete cosine transforms of any even length whose half factors
// into two, three and five. Every transform codec shares these.
use std::{
    collections::HashMap,
    f64::consts::PI,
    sync::{Arc, LazyLock, Mutex},
};
type Complex = (f64, f64);
fn mul((a, b): Complex, (c, d): Complex) -> Complex {
    (a * c - b * d, a * d + b * c)
}
fn add((a, b): Complex, (c, d): Complex) -> Complex {
    (a + c, b + d)
}
fn sub((a, b): Complex, (c, d): Complex) -> Complex {
    (a - c, b - d)
}
fn turn(x: f64) -> Complex {
    let (s, c) = (-2. * PI * x).sin_cos();
    (c, s)
}
struct Pass {
    radix: usize,
    done: usize,
    tw: Vec<Complex>,
}
impl Pass {
    fn apply(&self, x: &[Complex], y: &mut [Complex]) {
        let n = x.len();
        let Self {
            radix: p,
            done,
            ref tw,
        } = *self;
        let m = n / (done * p);
        for j in 0..m {
            let out = &mut y[j * done * p..(j + 1) * done * p];
            for k in 0..done {
                let tw = &tw[k * (p - 1)..(k + 1) * (p - 1)];
                let a = x[j * done + k];
                let get = |q: usize| mul(x[(j + q * m) * done + k], tw[q - 1]);
                self.butterfly(out, k, a, get);
            }
        }
    }
    fn butterfly(&self, out: &mut [Complex], k: usize, a: Complex, get: impl Fn(usize) -> Complex) {
        let (p, done) = (self.radix, self.done);
        match p {
            2 => {
                let b = get(1);
                out[k] = add(a, b);
                out[k + done] = sub(a, b);
            }
            4 => {
                let (b, c, d) = (get(1), get(2), get(3));
                let (s, t) = (add(a, c), sub(a, c));
                let (u, v) = (add(b, d), sub(b, d));
                let v = (v.1, -v.0);
                out[k] = add(s, u);
                out[k + done] = add(t, v);
                out[k + 2 * done] = sub(s, u);
                out[k + 3 * done] = sub(t, v);
            }
            _ => {
                for r in 0..p {
                    out[k + r * done] = (1..p).fold(a, |sum, q| {
                        add(sum, mul(get(q), turn((q * r % p) as f64 / p as f64)))
                    })
                }
            }
        }
    }
}

struct Plan {
    /// Rotation before and after the half-length transform.
    twist: Vec<Complex>,
    /// Radix and twiddles of each pass.
    passes: Vec<Pass>,
}
static PLANS: LazyLock<Mutex<HashMap<usize, Arc<Plan>>>> = LazyLock::new(Default::default);
impl Plan {
    fn get(n: usize) -> Arc<Self> {
        let mut plans = PLANS.lock().unwrap_or_else(|e| e.into_inner());
        plans
            .entry(n)
            .or_insert_with(|| Arc::new(Self::new(n)))
            .clone()
    }
    fn new(n: usize) -> Self {
        let mut left = n / 2;
        let mut done = 1;
        let mut passes = vec![];
        while left > 1 {
            let p = [4, 2, 3, 5]
                .into_iter()
                .find(|p| left.is_multiple_of(*p))
                .expect("transform length");
            let tw = (0..done)
                .flat_map(|k| (1..p).map(move |q| turn((k * q) as f64 / (done * p) as f64)))
                .collect();
            passes.push(Pass { radix: p, done, tw });
            left /= p;
            done *= p;
        }
        Self {
            twist: (0..n / 2)
                .map(|j| turn((8 * j + 1) as f64 / (16 * n) as f64))
                .collect(),
            passes,
        }
    }
    fn fft(&self, mut x: Vec<Complex>) -> Vec<Complex> {
        let n = x.len();
        let mut y = vec![(0., 0.); n];
        for pass in &self.passes {
            pass.apply(&x, &mut y);
            std::mem::swap(&mut x, &mut y);
        }
        x
    }
    /// DCT-IV: sum of x[i] cos(pi / n (i + 1/2) (k + 1/2)).
    fn cosine(&self, x: &[f64]) -> Vec<f64> {
        let n = x.len();
        let z = self.fft(
            (0..n / 2)
                .map(|j| mul((x[2 * j], x[n - 1 - 2 * j]), self.twist[j]))
                .collect(),
        );
        let mut y = vec![0.; n];
        for (k, (&v, &t)) in z.iter().zip(&self.twist).enumerate() {
            let (re, im) = mul(v, t);
            y[2 * k] = re;
            y[n - 1 - 2 * k] = -im;
        }
        y
    }
}
/// Twice as many time aliased samples as coefficients, scaled by 1 / n.
pub(super) fn inverse(x: &[f64]) -> Vec<f64> {
    let n = x.len();
    let d = Plan::get(n).cosine(x);
    let scale = 1. / n as f64;
    (0..2 * n)
        .map(|i| {
            let j = i + n / 2;
            scale
                * if j < n {
                    d[j]
                } else if j < 2 * n {
                    -d[2 * n - 1 - j]
                } else {
                    -d[j - 2 * n]
                }
        })
        .collect()
}
/// Coefficients which `inverse` turns back into the windowed input and its
/// alias.
pub(super) fn forward(x: &[f64]) -> Vec<f64> {
    let n = x.len() / 2;
    let mut d = vec![0.; n];
    for (i, &v) in x.iter().enumerate() {
        let j = i + n / 2;
        if j < n {
            d[j] += v
        } else if j < 2 * n {
            d[2 * n - 1 - j] -= v
        } else {
            d[j - 2 * n] -= v
        }
    }
    let mut y = Plan::get(n).cosine(&d);
    y.iter_mut().for_each(|v| *v *= 2.);
    y
}
#[test]
fn transforms_match_their_definition() {
    for n in [4, 12, 32, 120, 128, 960] {
        let x: Vec<f64> = (0..n)
            .map(|i| ((i * i * 7 + 3) % 31) as f64 - 15.)
            .collect();
        let y = inverse(&x);
        for i in [0, 1, n / 2, n - 1, n, 2 * n - 1] {
            let v: f64 = (0..n)
                .map(|k| {
                    x[k] * (PI / n as f64 * (i as f64 + 0.5 + n as f64 / 2.) * (k as f64 + 0.5))
                        .cos()
                })
                .sum();
            assert!((y[i] - v / n as f64).abs() < 1e-9, "{n} {i}");
        }
        // The aliased half cancels out in the first and last quarter.
        let mut input = vec![0.; 2 * n];
        input[n / 4] = 1.;
        let z = inverse(&forward(&input));
        assert!((z[n / 4] - 1.).abs() < 1e-9 && (z[n - 1 - n / 4] + 1.).abs() < 1e-9);
    }
}

#[test]
fn mixed_radix_fft_matches_direct_complex_transform() {
    let n = 120;
    let input: Vec<_> = (0..n).map(|i| ((i % 3) as f64, (i % 7) as f64)).collect();
    let actual = Plan::new(2 * n).fft(input.clone());
    for (k, &value) in actual.iter().enumerate() {
        let expected = input
            .iter()
            .enumerate()
            .fold((0., 0.), |sum, (i, &sample)| {
                add(sum, mul(sample, turn((i * k) as f64 / n as f64)))
            });
        let error = sub(value, expected);
        assert!(error.0.hypot(error.1) < 1e-9, "bin {k}");
    }
}
