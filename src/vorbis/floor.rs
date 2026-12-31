//! Vorbis floor types 0 (line spectral pairs) and 1 (piecewise segments).
use super::{Book, Input, ilog};
struct Class {
    dim: usize,
    sub: usize,
    master: usize,
    books: Vec<usize>,
}
pub(super) enum Floor {
    Line(Segments),
    Spectral(Lsp),
}
// Floor type 0: line spectral pairs over a Bark-scaled frequency axis.
pub(super) struct Lsp {
    order: usize,
    rate: f64,
    map: usize,
    bits: usize,
    offset: f64,
    books: Vec<usize>,
}
impl Lsp {
    fn read(b: &mut Input) -> Option<Self> {
        let f = Self {
            order: b.get(8)?,
            rate: b.get(16)? as f64,
            map: b.get(16)?,
            bits: b.get(6)?,
            offset: b.get(8)? as f64,
            books: (0..=b.get(4)?)
                .map(|_| b.get(8))
                .collect::<Option<Vec<_>>>()?,
        };
        (f.order > 0 && f.rate > 0. && f.map > 0 && f.bits <= 32).then_some(f)
    }
    fn curve(&self, b: &mut Input, books: &[Book], n: usize) -> Option<Option<Vec<f64>>> {
        let amplitude = b.get(self.bits)?;
        if amplitude == 0 {
            return Some(None);
        }
        let book = books.get(*self.books.get(b.get(ilog(self.books.len()))?)?)?;
        let mut pairs: Vec<f64> = Vec::with_capacity(self.order + book.dim);
        while pairs.len() < self.order {
            let base = pairs.last().copied().unwrap_or(0.);
            pairs.extend(book.vector(b)?.iter().map(|v| v + base));
        }
        let pairs: Vec<_> = pairs[..self.order].iter().map(|v| v.cos()).collect();
        let bark = |x: f64| {
            13.1 * (0.00074 * x).atan() + 2.24 * (0.0000000185 * x * x).atan() + 0.0001 * x
        };
        let mut out = Vec::with_capacity(n);
        let mut last = (usize::MAX, 0.);
        for i in 0..n {
            let z = bark(self.rate * i as f64 / (2 * n) as f64) * self.map as f64
                / bark(self.rate / 2.);
            let k = (z as usize).min(self.map - 1);
            if k != last.0 {
                last = (k, self.gain(&pairs, amplitude, k));
            }
            out.push(last.1);
        }
        Some(Some(out))
    }
    fn gain(&self, pairs: &[f64], amplitude: usize, k: usize) -> f64 {
        let top = (1u64 << self.bits) as f64 - 1.;
        let w = (std::f64::consts::PI * k as f64 / self.map as f64).cos();
        let product = |first: usize| -> f64 {
            pairs[first..]
                .iter()
                .step_by(2)
                .map(|c| 4. * (c - w) * (c - w))
                .product()
        };
        let odd = if self.order > 1 { product(1) } else { 1. };
        let (p, q) = if self.order % 2 == 1 {
            ((1. - w * w) * odd, product(0) / 4.)
        } else {
            ((1. - w) / 2. * odd, (1. + w) / 2. * product(0))
        };
        let level = amplitude as f64 * self.offset / (top * (p + q).sqrt()) - self.offset;
        (0.11512925 * level).exp()
    }
}
impl Floor {
    pub(super) fn read(b: &mut Input) -> Option<Self> {
        Some(match b.get(16)? {
            0 => Self::Spectral(Lsp::read(b)?),
            1 => Self::Line(Segments::read(b)?),
            _ => return None,
        })
    }
    pub(super) fn curve(
        &self,
        b: &mut Input,
        books: &[Book],
        n: usize,
    ) -> Option<Option<Vec<f64>>> {
        match self {
            Self::Line(f) => f.curve(b, books, n),
            Self::Spectral(f) => f.curve(b, books, n),
        }
    }
}
pub(super) struct Segments {
    parts: Vec<usize>,
    classes: Vec<Class>,
    x: Vec<usize>,
    mult: usize,
}
impl Segments {
    fn read(b: &mut Input) -> Option<Self> {
        let parts = (0..b.get(5)?)
            .map(|_| b.get(4))
            .collect::<Option<Vec<_>>>()?;
        let classes = Self::classes(&parts, b)?;
        let mult = b.get(2)? + 1;
        let width = b.get(4)?;
        let mut x = vec![0, 1 << width];
        for &p in &parts {
            for _ in 0..classes[p].dim {
                let v = b.get(width)?;
                if x.contains(&v) || x.len() == 65 {
                    return None;
                }
                x.push(v)
            }
        }
        Some(Self {
            parts,
            classes,
            x,
            mult,
        })
    }
    fn classes(parts: &[usize], b: &mut Input) -> Option<Vec<Class>> {
        let mut classes = vec![];
        for _ in 0..parts.iter().max().map_or(0, |i| i + 1) {
            let dim = b.get(3)? + 1;
            let sub = b.get(2)?;
            let master = if sub > 0 { b.get(8)? } else { 0 };
            let books = (0..1 << sub)
                .map(|_| b.get(8))
                .collect::<Option<Vec<_>>>()?;
            classes.push(Class {
                dim,
                sub,
                master,
                books,
            })
        }
        Some(classes)
    }
    fn curve(&self, b: &mut Input, books: &[Book], n: usize) -> Option<Option<Vec<f64>>> {
        if !b.bit()? {
            return Some(None);
        }
        let range = [256, 128, 86, 64][self.mult - 1];
        let mut y = self.heights(b, books, range)?;
        let order = self.order(&mut y, range)?;
        let x = &self.x;
        let mut result = vec![];
        let gain = |v: i32| 10f64.powf((v - 255) as f64 * 7. / 256.);
        for pair in order.windows(2) {
            let (i, j) = (pair[0], pair[1]);
            let a = y[i] * self.mult as i32;
            let d = y[j] * self.mult as i32 - a;
            for k in x[i]..x[j].min(n) {
                result.push(gain(a + d * (k - x[i]) as i32 / (x[j] - x[i]) as i32))
            }
        }
        result.resize(n, gain(y[1] * self.mult as i32));
        Some(Some(result))
    }

    fn heights(&self, b: &mut Input, books: &[Book], range: usize) -> Option<Vec<i32>> {
        let width = ilog(range - 1);
        let mut y = vec![b.get(width)? as i32, b.get(width)? as i32];
        for &p in &self.parts {
            let c = &self.classes[p];
            let mut code = if c.sub == 0 {
                0
            } else {
                books.get(c.master)?.symbol(b)?
            };
            for _ in 0..c.dim {
                let k = c.books[code & (c.books.len() - 1)];
                code >>= c.sub;
                y.push(if k == 0 {
                    0
                } else {
                    books.get(k - 1)?.symbol(b)? as i32
                });
            }
        }
        Some(y)
    }
    fn order(&self, y: &mut [i32], range: usize) -> Option<Vec<usize>> {
        let x = &self.x;
        let mut on = vec![false; x.len()];
        on[0] = true;
        on[1] = true;
        for i in 2..x.len() {
            let lo = (0..i).filter(|&j| x[j] < x[i]).max_by_key(|&j| x[j])?;
            let hi = (0..i).filter(|&j| x[j] > x[i]).min_by_key(|&j| x[j])?;
            let pred = y[lo] + (y[hi] - y[lo]) * (x[i] - x[lo]) as i32 / (x[hi] - x[lo]) as i32;
            let v = y[i];
            if v != 0 {
                on[lo] = true;
                on[hi] = true;
                on[i] = true
            }
            y[i] = Self::adjust(v, pred, range as i32);
            if !(0..range as i32).contains(&y[i]) {
                return None;
            }
        }
        let mut order = (0..x.len()).filter(|&i| on[i]).collect::<Vec<_>>();
        order.sort_by_key(|&i| x[i]);
        Some(order)
    }
    fn adjust(v: i32, pred: i32, range: i32) -> i32 {
        let l = pred;
        let h = range - pred;
        if v >= 2 * l.min(h) {
            if h > l {
                pred + v - l
            } else {
                pred - v + h - 1
            }
        } else if v % 2 == 1 {
            pred - (v + 1) / 2
        } else {
            pred + v / 2
        }
    }
}
