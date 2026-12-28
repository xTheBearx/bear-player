// MPEG-4 AAC Low Complexity, 1024/128 coefficient filter bank.
use super::{
    LIMIT, Media,
    bits::Bits,
    coeff::{BAND128, BAND1024},
};
use std::f64::consts::PI;
pub const RATES: [usize; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];
pub fn header(b: &[u8]) -> Option<(usize, usize, usize, usize)> {
    let h = b.get(..7)?;
    if h[0] != 255 || h[1] & 246 != 240 || h[2] >> 6 != 1 || h[6] & 3 != 0 {
        return None;
    }
    let idx = (h[2] >> 2 & 15) as usize;
    let nc = ((h[2] & 1) * 4 + (h[3] >> 6)) as usize;
    let len = ((h[3] & 3) as usize * 2048 + h[4] as usize * 8 + (h[5] >> 5) as usize) as usize;
    let start = if h[1] & 1 == 0 { 9 } else { 7 };
    (idx < 13 && (1..=2).contains(&nc) && len > start).then_some((idx, nc, start, len))
}
#[derive(Clone)]
struct Windows {
    seq: usize,
    kbd: bool,
    max: usize,
    groups: Vec<usize>,
    edges: &'static [usize],
}
impl Windows {
    fn parse(r: &mut Bits, idx: usize) -> Option<Self> {
        if r.flag()? {
            return None;
        }
        let seq = r.get(2)?;
        let kbd = r.flag()?;
        let short = seq == 2;
        let max = r.get(if short { 4 } else { 6 })?;
        let mut groups = vec![1];
        if short {
            for _ in 0..7 {
                if r.flag()? {
                    *groups.last_mut()? += 1
                } else {
                    groups.push(1)
                }
            }
        } else if r.flag()? {
            return None;
        }
        let edges = if short { BAND128[idx] } else { BAND1024[idx] };
        (max < edges.len()).then_some(Self {
            seq,
            kbd,
            max,
            groups,
            edges,
        })
    }
    fn bands(&self) -> Vec<(usize, usize, usize)> {
        let mut v = vec![];
        let mut base = 0;
        for (i, &count) in self.groups.iter().enumerate() {
            for j in 0..self.max {
                for win in base..base + count {
                    v.push((
                        i * self.max + j,
                        win * 128 + self.edges[j],
                        win * 128 + self.edges[j + 1],
                    ))
                }
            }
            base += count
        }
        v
    }
}
struct Filter {
    start: usize,
    end: usize,
    reverse: bool,
    lpc: Vec<f64>,
}
struct Channel {
    w: Windows,
    books: Vec<usize>,
    gain: Vec<f64>,
    x: [f64; 1024],
    filters: Vec<Filter>,
}
impl Channel {
    fn parse(r: &mut Bits, idx: usize, common: Option<&Windows>, rng: &mut u32) -> Option<Self> {
        let mut sf = r.get(8)? as i32;
        let w = match common {
            Some(v) => v.clone(),
            None => Windows::parse(r, idx)?,
        };
        let short = w.seq == 2;
        let width = if short { 3 } else { 5 };
        let mut books = vec![];
        for _ in &w.groups {
            let end = books.len() + w.max;
            while books.len() < end {
                let cb = r.get(4)?;
                if cb == 12 {
                    return None;
                }
                let mut n = 0;
                loop {
                    let v = r.get(width)?;
                    n += v;
                    if n > end - books.len() {
                        return None;
                    }
                    if v != (1 << width) - 1 {
                        break;
                    }
                }
                if n == 0 {
                    return None;
                }
                books.resize(books.len() + n, cb)
            }
        }
        let mut noise = sf - 90;
        let mut first = true;
        let mut intensity = 0;
        let mut gain = vec![];
        for &cb in &books {
            let d = if cb == 0 {
                0
            } else if cb == 13 && first {
                first = false;
                r.get(9)? as i32 - 256
            } else {
                r.code(17)? as i32 - 60
            };
            let exponent = match cb {
                0 => 0,
                13 => {
                    noise += d;
                    noise.clamp(-100, 155)
                }
                14 | 15 => {
                    intensity += d;
                    -intensity.clamp(-155, 100)
                }
                _ => {
                    sf += d;
                    if !(0..=255).contains(&sf) {
                        return None;
                    }
                    sf - 100
                }
            };
            gain.push(2f64.powf(exponent as f64 / 4.))
        }
        let mut pulses = vec![];
        if r.flag()? {
            if short {
                return None;
            }
            let n = 1 + r.get(2)?;
            let mut line = *w.edges.get(r.get(6)?)?;
            for _ in 0..n {
                line += r.get(5)?;
                pulses.push((line, r.get(4)? as i32))
            }
        }
        let mut filters = vec![];
        if r.flag()? {
            let limit = if short {
                [9, 9, 10, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14][idx]
            } else {
                [31, 31, 34, 40, 42, 51, 46, 46, 42, 42, 42, 39, 39][idx]
            };
            for win in 0..if short { 8 } else { 1 } {
                let count = r.get(if short { 1 } else { 2 })?;
                if count == 0 {
                    continue;
                }
                let precision = 3 + r.get(1)?;
                let mut top = w.edges.len() - 1;
                for _ in 0..count {
                    let bottom = top.saturating_sub(r.get(if short { 4 } else { 6 })?);
                    let order = r.get(if short { 3 } else { 5 })?;
                    if order > if short { 7 } else { 12 } {
                        return None;
                    }
                    if order > 0 {
                        let reverse = r.flag()?;
                        let n = precision - r.get(1)?;
                        let mut lpc = vec![];
                        for _ in 0..order {
                            let mut v = r.get(n)? as i32;
                            if v >= 1 << (n - 1) {
                                v -= 1 << n
                            }
                            let k = (PI * v as f64
                                / ((1i32 << precision) + if v < 0 { 1 } else { -1 }) as f64)
                                .sin();
                            let old = lpc.clone();
                            for (i, a) in lpc.iter_mut().enumerate() {
                                *a += k * old[old.len() - 1 - i]
                            }
                            lpc.push(k)
                        }
                        let bound = |s: usize| win * 128 + w.edges[s.min(w.max).min(limit)];
                        filters.push(Filter {
                            start: bound(bottom),
                            end: bound(top),
                            reverse,
                            lpc,
                        })
                    }
                    top = bottom
                }
            }
        }
        if r.flag()? {
            return None;
        }
        let mut q = [0i32; 1024];
        let mut x = [0.; 1024];
        for (i, start, end) in w.bands() {
            let cb = books[i];
            if cb == 13 {
                let mut energy = 0.;
                for v in &mut x[start..end] {
                    *rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                    *v = (*rng as i32) as f64;
                    energy += *v * *v
                }
                let scale = gain[i] / energy.sqrt();
                for v in &mut x[start..end] {
                    *v *= scale
                }
                continue;
            }
            if cb == 0 || cb >= 14 {
                continue;
            }
            let stride = if cb < 5 { 4 } else { 2 };
            let radix = match cb {
                1..=4 => 3,
                5 | 6 => 9,
                7 | 8 => 8,
                9 | 10 => 13,
                _ => 17,
            };
            let signed = matches!(cb, 1 | 2 | 5 | 6);
            for group in q[start..end].chunks_exact_mut(stride) {
                let mut symbol = r.code(17 + cb)? as i32;
                for v in group.iter_mut().rev() {
                    *v = symbol % radix - if signed { radix / 2 } else { 0 };
                    symbol /= radix
                }
                if !signed {
                    for v in group.iter_mut() {
                        if *v != 0 && r.flag()? {
                            *v = -*v
                        }
                    }
                }
                if cb == 11 {
                    for v in group {
                        if v.abs() == 16 {
                            let mut n = 4;
                            while r.flag()? {
                                n += 1;
                                if n > 12 {
                                    return None;
                                }
                            }
                            *v = v.signum() * ((1 << n) + r.get(n)? as i32)
                        }
                    }
                }
            }
        }
        for (i, d) in pulses {
            let v = q.get_mut(i)?;
            *v += if *v > 0 { d } else { -d }
        }
        for (i, start, end) in w.bands() {
            if books[i] != 13 {
                for j in start..end {
                    let v = q[j] as f64;
                    x[j] = v.signum() * v.abs().powf(4. / 3.) * gain[i]
                }
            }
        }
        Some(Self {
            w,
            books,
            gain,
            x,
            filters,
        })
    }
    fn filter(&mut self) {
        for f in &self.filters {
            let slice = &mut self.x[f.start..f.end];
            if f.reverse {
                slice.reverse()
            }
            for j in 0..slice.len() {
                for k in 0..j.min(f.lpc.len()) {
                    slice[j] -= f.lpc[k] * slice[j - 1 - k]
                }
            }
            if f.reverse {
                slice.reverse()
            }
        }
    }
}
pub(super) fn window(n: usize, kbd: bool) -> Vec<f64> {
    if !kbd {
        return (0..n)
            .map(|i| (PI * (i as f64 + 0.5) / (2 * n) as f64).sin())
            .collect();
    }
    let mut sum = 0.;
    let mut result = vec![];
    for i in 0..=n {
        let z = 2. * i as f64 / n as f64 - 1.;
        let a = (PI
            * if n == 128 {
                6.
            } else if n == 256 {
                5.
            } else {
                4.
            })
        .powi(2)
            * (1. - z * z)
            / 4.;
        let (mut v, mut term) = (1., 1.);
        for k in 1..40 {
            term *= a / (k * k) as f64;
            v += term
        }
        sum += v;
        if i < n {
            result.push(sum)
        }
    }
    result.iter_mut().for_each(|v| *v = (*v / sum).sqrt());
    result
}
// Factor the IMDCT into a DCT-IV via a zero-padded, phase-shifted FFT.
pub(super) fn inverse(x: &[f64]) -> Vec<f64> {
    let n = x.len();
    let size = 2 * n;
    let mut z = vec![(0., 0.); size];
    for (i, &v) in x.iter().enumerate() {
        let (s, c) = (PI * i as f64 / size as f64).sin_cos();
        z[i.reverse_bits() >> (usize::BITS - size.ilog2())] = (v * c, v * s)
    }
    let mut span = 2;
    while span <= size {
        let (s, c) = (2. * PI / span as f64).sin_cos();
        for row in z.chunks_exact_mut(span) {
            let (mut a, mut b) = (1., 0.);
            for i in 0..span / 2 {
                let j = i + span / 2;
                let (u, v) = row[j];
                let (p, q) = row[i];
                let (re, im) = (a * u - b * v, a * v + b * u);
                row[i] = (p + re, q + im);
                row[j] = (p - re, q - im);
                (a, b) = (a * c - b * s, b * c + a * s)
            }
        }
        span *= 2
    }
    let d: Vec<_> = (0..n)
        .map(|i| {
            let (s, c) = (PI * (i as f64 + 0.5) / size as f64).sin_cos();
            (z[i].0 * c - z[i].1 * s) / n as f64
        })
        .collect();
    (0..size)
        .map(|i| {
            let j = i + n / 2;
            if j < n {
                d[j]
            } else if j < size {
                -d[size - 1 - j]
            } else {
                -d[j - size]
            }
        })
        .collect()
}
#[derive(Default)]
pub struct Decoder {
    sbr: super::sbr::Sbr,
    pub enhanced: bool,
    last: [Vec<f64>; 2],
    shape: [bool; 2],
    rng: u32,
}
impl Decoder {
    fn render(&mut self, mut ch: Channel, c: usize) -> Vec<f32> {
        ch.filter();
        let mut y = [0.; 2048];
        let seq = ch.w.seq;
        let prev = self.shape[c];
        self.shape[c] = ch.w.kbd;
        if seq == 2 {
            for i in 0..8 {
                let v = inverse(&ch.x[i * 128..i * 128 + 128]);
                let a = window(128, if i == 0 { prev } else { ch.w.kbd });
                let b = window(128, ch.w.kbd);
                for j in 0..256 {
                    y[448 + i * 128 + j] += v[j] * if j < 128 { a[j] } else { b[255 - j] }
                }
            }
        } else {
            let v = inverse(&ch.x);
            for side in 0..2 {
                let short = if side == 0 { seq == 3 } else { seq == 1 };
                let win = window(
                    if short { 128 } else { 1024 },
                    if side == 0 { prev } else { ch.w.kbd },
                );
                for i in 0..1024 {
                    let j = if side == 0 { i } else { 2047 - i };
                    y[j] = v[j]
                        * if short {
                            if i < 448 {
                                0.
                            } else if i >= 576 {
                                1.
                            } else {
                                win[i - 448]
                            }
                        } else {
                            win[i]
                        }
                }
            }
        }
        self.last[c].resize(1024, 0.);
        let samples = (0..1024)
            .map(|i| ((y[i] + self.last[c][i]) / 32768.) as f32)
            .collect();
        self.last[c].copy_from_slice(&y[1024..]);
        samples
    }
    pub fn packet(
        &mut self,
        data: &[u8],
        idx: usize,
        nc: usize,
        out: &mut Vec<[f32; 2]>,
    ) -> Option<()> {
        if idx >= 13 || out.len() + 1024 > LIMIT / 8 {
            return None;
        }
        // Make perceptual noise reproducible across seeks without storing RNG checkpoints.
        self.rng = data
            .iter()
            .fold(0x72154b7du32, |v, &b| v.rotate_left(5) ^ b as u32);
        let mut r = Bits::new(data);
        let start = out.len();
        let mut decoded = false;
        loop {
            match r.get(3)? {
                id @ 0..=1 => {
                    if decoded || nc != id + 1 {
                        return None;
                    }
                    decoded = true;
                    r.skip(4)?;
                    let mut mask = vec![];
                    let common = if id == 1 && r.flag()? {
                        let w = Windows::parse(&mut r, idx)?;
                        let mode = r.get(2)?;
                        if mode == 3 {
                            return None;
                        }
                        for _ in 0..w.max * w.groups.len() {
                            mask.push(mode == 2 || mode == 1 && r.flag()?)
                        }
                        Some(w)
                    } else {
                        None
                    };
                    let mut a = Channel::parse(&mut r, idx, common.as_ref(), &mut self.rng)?;
                    let mut b = if id == 1 {
                        Some(Channel::parse(&mut r, idx, common.as_ref(), &mut self.rng)?)
                    } else {
                        None
                    };
                    if let (Some(w), Some(b)) = (common, &mut b) {
                        for (i, start, end) in w.bands() {
                            for j in start..end {
                                if b.books[i] >= 14 {
                                    b.x[j] = a.x[j]
                                        * b.gain[i]
                                        * if (b.books[i] == 14) ^ mask[i] {
                                            -1.
                                        } else {
                                            1.
                                        }
                                } else if mask[i] && a.books[i] != 13 && b.books[i] != 13 {
                                    let (x, y) = (a.x[j], b.x[j]);
                                    a.x[j] = x + y;
                                    b.x[j] = x - y
                                }
                            }
                        }
                    }
                    let l = self.render(a, 0);
                    let h = if let Some(b) = b {
                        self.render(b, 1)
                    } else {
                        l.clone()
                    };
                    out.extend(l.into_iter().zip(h).map(|(x, y)| [x, y]))
                }
                6 => {
                    let mut n = r.get(4)?;
                    if n == 15 {
                        n = 14 + r.get(8)?
                    }
                    let end = r.pos + n * 8;
                    if end > r.end {
                        return None;
                    }
                    if n > 0 && decoded {
                        let ty = r.get(4)?;
                        if ty == 13 || ty == 14 {
                            if ty == 14 {
                                r.skip(10)?
                            }
                            let mut payload = r.clone();
                            payload.end = end;
                            self.sbr.apply(&mut payload, 2 * RATES[idx], nc, out)?;
                            self.enhanced = true;
                        }
                    }
                    r.pos = end;
                }
                7 => {
                    return (decoded
                        && out.len() - start == if self.enhanced { 2048 } else { 1024 })
                    .then_some(());
                }
                _ => return None,
            }
        }
    }
}
pub fn decode(m: &mut Media, mut b: &[u8]) -> Option<()> {
    let mut d = Decoder::default();
    while !b.is_empty() {
        let (idx, nc, start, len) = header(b)?;
        if !m.samples.is_empty() && m.rate != (RATES[idx] << d.enhanced as usize) as u32 {
            return None;
        }
        m.rate = RATES[idx] as u32;
        d.packet(b.get(start..len)?, idx, nc, &mut m.samples)?;
        m.rate <<= d.enhanced as usize;
        b = &b[len..]
    }
    Some(())
}
pub fn config(b: &[u8]) -> Option<(usize, usize)> {
    let mut r = Bits::new(b);
    let object = r.get(5)?;
    let idx = r.get(4)?;
    let nc = r.get(4)?;
    if idx >= 13 || !(1..=2).contains(&nc) {
        return None;
    }
    if object == 5 || (object == 29 && nc == 1) {
        let ext = r.get(4)?;
        if *RATES.get(ext)? != RATES[idx] * 2 || r.get(5)? != 2 {
            return None;
        }
    } else if object != 2 {
        return None;
    }
    (r.get(3)? == 0).then_some((idx, nc))
}
pub fn unit(data: &[u8], idx: usize, nc: usize) -> Option<usize> {
    let mut out = vec![];
    Decoder::default().packet(data, idx, nc, &mut out)?;
    Some(out.len())
}
