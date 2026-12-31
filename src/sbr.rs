// Decode spectral band replication and parametric stereo for AAC.
mod ps;
// MPEG-4 Audio SBR. Frequency boundaries use 64-channel QMF bins.
use super::{
    bits::Bits,
    qmf::{OFFSET, WINDOW},
};
use std::{f64::consts::PI, sync::LazyLock};
#[derive(Default, Clone)]
struct Header {
    high: Vec<usize>,
    low: Vec<usize>,
    noise: Vec<usize>,
    amp: bool,
    limiter: usize,
    gain: usize,
    interp: bool,
    smooth: bool,
    source: Vec<usize>,
}
fn geometric(a: usize, b: usize, n: usize) -> Option<Vec<usize>> {
    if n == 0 || b <= a {
        return None;
    }
    let mut last = a;
    let mut v = vec![];
    for i in 1..=n {
        let x = (a as f64 * (b as f64 / a as f64).powf(i as f64 / n as f64)).round() as usize;
        v.push(x.checked_sub(last)?);
        last = x
    }
    v.sort_unstable();
    Some(v)
}
impl Header {
    fn parse(r: &mut Bits, rate: usize) -> Option<Self> {
        let amp = r.flag()?;
        let start = r.get(4)?;
        let stop = r.get(4)?;
        let cross = r.get(3)?;
        r.skip(2)?;
        let extra = r.flag()?;
        let ext = r.flag()?;
        let (scale, alter, nq) = if extra {
            (r.get(2)?, r.flag()?, r.get(2)?)
        } else {
            (2, true, 2)
        };
        let (limiter, gain, interp, smooth) = if ext {
            (r.get(2)?, r.get(2)?, r.flag()?, !r.flag()?)
        } else {
            (2, 2, true, true)
        };
        let row = match rate {
            16000 => 0,
            22050 => 1,
            24000 => 2,
            32000 => 3,
            44100 | 48000 | 64000 => 4,
            88200 | 96000 => 5,
            _ => return None,
        };
        let base = if rate < 32000 {
            3000
        } else if rate < 64000 {
            4000
        } else {
            5000
        };
        let k0 = ((128 * base + rate / 2) / rate) as i32 + OFFSET[row][start];
        if k0 < 1 || k0 > 32 {
            return None;
        }
        let k0 = k0 as usize;
        let low = (256 * base + rate / 2) / rate;
        let k2 = if stop >= 14 {
            k0 * (stop - 12)
        } else {
            low + geometric(low, 64, 13)?[..stop].iter().sum::<usize>()
        }
        .min(64);
        if k2 <= k0 {
            return None;
        }
        let mut widths = if scale == 0 {
            let step = if alter { 2 } else { 1 };
            let n = 2 * ((k2 - k0 + (step - 1)) / (2 * step));
            if n == 0 {
                return None;
            }
            let mut w = vec![step; n];
            if k0 + n * step > k2 {
                for v in w.iter_mut().take(k0 + n * step - k2) {
                    *v -= 1
                }
            } else {
                for v in w.iter_mut().rev().take(k2 - k0 - n * step) {
                    *v += 1
                }
            }
            w
        } else {
            let split = if k2 * 10000 > k0 * 22449 { 2 * k0 } else { k2 };
            let bands = |l: usize, h: usize, warp: f64| {
                2 * ((7 - scale) as f64 * (h as f64 / l as f64).log2() / warp).round() as usize
            };
            let mut a = geometric(k0, split, bands(k0, split, 1.))?;
            if split < k2 {
                let mut b = geometric(split, k2, bands(split, k2, if alter { 1.3 } else { 1. }))?;
                let end = b.len() - 1;
                let d = a.last()?.saturating_sub(b[0]).min((b[end] - b[0]) / 2);
                b[0] += d;
                b[end] -= d;
                b.sort_unstable();
                a.extend(b)
            }
            a
        };
        if widths.contains(&0) || cross >= widths.len() {
            return None;
        }
        widths.insert(0, k0);
        for i in 1..widths.len() {
            widths[i] += widths[i - 1]
        }
        let high = widths[cross..].to_vec();
        let kx = high[0];
        if kx > 32 {
            return None;
        }
        let n = high.len() - 1;
        let mut low = vec![kx];
        for i in 1..=n.div_ceil(2) {
            low.push(high[2 * i - n % 2])
        }
        let count = ((nq as f64 * (k2 as f64 / kx as f64).log2()).round() as usize).clamp(1, 5);
        let mut noise = vec![kx];
        let mut j = 0;
        for i in 0..count {
            j += (low.len() - 1 - j) / (count - i);
            noise.push(low[j])
        }
        let mut source = vec![0; 64];
        let mut dst = kx;
        let goal = (2048000 + rate / 2) / rate;
        let mut limit = widths.iter().copied().find(|&v| v >= goal).unwrap_or(k2);
        while dst < k2 {
            let mut end = widths
                .iter()
                .copied()
                .rev()
                .find(|&e| e <= limit && e > dst && e - dst + ((e + k0) & 1) < k0);
            if end.is_none() && limit < k2 {
                limit = k2;
                continue;
            }
            let e = end.take()?;
            let src = k0.checked_sub((e - dst) + ((e + k0) & 1))?;
            for i in dst..e {
                source[i] = src + i - dst
            }
            dst = e;
            if limit.saturating_sub(dst) < 3 {
                limit = k2
            }
        }
        Some(Self {
            amp,
            limiter,
            gain,
            interp,
            smooth,
            high,
            low,
            noise,
            source,
        })
    }
}
#[derive(Default, Clone)]
struct Grid {
    edges: Vec<usize>,
    fine: Vec<bool>,
    split: usize,
    attack: Option<usize>,
    dt: Vec<bool>,
    dn: Vec<bool>,
    inverse: Vec<usize>,
}
impl Grid {
    fn parse(r: &mut Bits) -> Option<Self> {
        let class = r.get(2)?;
        let mut edges = vec![];
        let mut fine = vec![];
        let mut pointer = 0;
        if class == 0 {
            let n = 1 << r.get(2)?;
            if n > 4 {
                return None;
            }
            for i in 0..=n {
                edges.push(32 * i / n)
            }
            fine.resize(n, r.flag()?)
        } else {
            let start = if class >= 2 { 2 * r.get(2)? } else { 0 };
            let end = if class & 1 != 0 {
                32 + 2 * r.get(2)?
            } else {
                32
            };
            let l = if class >= 2 { r.get(2)? } else { 0 };
            let h = if class & 1 != 0 { r.get(2)? } else { 0 };
            let n = 1 + l + h;
            if n > 5 {
                return None;
            }
            edges = vec![0; n + 1];
            edges[0] = start;
            edges[n] = end;
            for i in 1..=l {
                edges[i] = edges[i - 1] + 4 + 4 * r.get(2)?
            }
            for i in 1..=h {
                edges[n - i] = edges[n - i + 1].checked_sub(4 + 4 * r.get(2)?)?
            }
            pointer = r.get(n.ilog2() as usize + 1)?;
            for _ in 0..n {
                fine.push(r.flag()?)
            }
            if class == 1 {
                fine.reverse()
            }
        }
        if edges.windows(2).any(|w| w[0] >= w[1]) {
            return None;
        }
        let n = fine.len();
        let split = if n == 1 {
            1
        } else {
            match class {
                0 => n / 2,
                2 => match pointer {
                    0 => 1,
                    1 => n - 1,
                    _ => pointer - 1,
                },
                _ => {
                    if pointer <= 1 {
                        n - 1
                    } else {
                        (n + 1).checked_sub(pointer)?
                    }
                }
            }
        };
        if split > n {
            return None;
        }
        Some(Self {
            edges,
            fine,
            split,
            attack: match class {
                2 if pointer > 1 => Some(pointer - 1),
                1 | 3 if pointer != 0 => Some((n + 1).checked_sub(pointer)?),
                _ => None,
            },
            ..Self::default()
        })
    }
    fn delta(&mut self, r: &mut Bits) -> Option<()> {
        for _ in &self.fine {
            self.dt.push(r.flag()?)
        }
        for _ in 0..self.fine.len().min(2) {
            self.dn.push(r.flag()?)
        }
        Some(())
    }
}
#[derive(Clone)]
struct History {
    energy: [i32; 64],
    noise: [i32; 64],
}
impl Default for History {
    fn default() -> Self {
        Self {
            energy: [0; 64],
            noise: [0; 64],
        }
    }
}
pub(super) struct Data {
    grid: Grid,
    energy: Vec<[f64; 64]>,
    noise: Vec<[f64; 64]>,
    tone: [bool; 64],
}
fn values(
    r: &mut Bits,
    edges: &[usize],
    delta: bool,
    coarse: bool,
    bal: bool,
    noise: bool,
    prev: &mut [i32; 64],
) -> Option<[f64; 64]> {
    let book = if noise && delta {
        67 + bal as usize
    } else {
        59 + 4 * coarse as usize + 2 * bal as usize + usize::from(!delta)
    };
    let bias = if coarse {
        if bal { 12 } else { 31 }
    } else if bal {
        24
    } else {
        60
    };
    let mut v = 0;
    let step = if bal { 2 } else { 1 };
    for (j, pair) in edges.windows(2).enumerate() {
        if !delta && j == 0 {
            v = r.get(if noise {
                5
            } else {
                7 - coarse as usize - bal as usize
            })? as i32
                * step
        } else {
            v = if delta { prev[pair[0]] } else { v };
            v += step * (r.code(book)? as i32 - bias)
        }
        if !(-128..=256).contains(&v) {
            return None;
        }
        prev[pair[0]..pair[1]].fill(v);
    }
    Some(prev.map(|v| v as f64 / if coarse { 1. } else { 2. }))
}
impl Data {
    fn energy(r: &mut Bits, h: &Header, g: Grid, bal: bool, hist: &mut History) -> Option<Self> {
        let mut energy = vec![];
        let coarse = h.amp && !(g.fine.len() == 1 && g.edges == [0, 32]);
        for (i, &fine) in g.fine.iter().enumerate() {
            energy.push(values(
                r,
                if fine { &h.high } else { &h.low },
                g.dt[i],
                coarse,
                bal,
                false,
                &mut hist.energy,
            )?)
        }
        Some(Self {
            grid: g,
            energy,
            noise: vec![],
            tone: [false; 64],
        })
    }
    fn noise(&mut self, r: &mut Bits, h: &Header, bal: bool, hist: &mut History) -> Option<()> {
        for &dt in &self.grid.dn {
            self.noise
                .push(values(r, &h.noise, dt, true, bal, true, &mut hist.noise)?)
        }
        Some(())
    }
}
#[derive(Default)]
pub struct Sbr {
    stereo: Option<ps::Stereo>,
    header: Option<Header>,
    history: [History; 2],
    banks: [Bank; 2],
}
impl Sbr {
    pub(super) fn parse(&mut self, r: &mut Bits, rate: usize, nc: usize) -> Option<Vec<Data>> {
        if r.flag()? {
            let header = Header::parse(r, rate)?;
            if self
                .header
                .as_ref()
                .is_none_or(|old| old.high != header.high)
            {
                for b in &mut self.banks {
                    b.seed = 0;
                    b.smoothing.clear()
                }
            }
            self.header = Some(header)
        }
        let h = self.header.as_ref()?;
        if r.flag()? {
            r.skip(nc * 4)?
        }
        let coupled = nc == 2 && r.flag()?;
        let mut grids = vec![Grid::parse(r)?];
        if nc == 2 {
            grids.push(if coupled {
                grids[0].clone()
            } else {
                Grid::parse(r)?
            })
        }
        for g in &mut grids {
            g.delta(r)?
        }
        for g in grids.iter_mut().take(if coupled { 1 } else { nc }) {
            for _ in 1..h.noise.len() {
                g.inverse.push(r.get(2)?)
            }
        }
        if coupled {
            grids[1].inverse = grids[0].inverse.clone()
        }
        let mut data = vec![];
        for (i, g) in grids.into_iter().enumerate() {
            let mut d = Data::energy(r, h, g, coupled && i == 1, &mut self.history[i])?;
            if coupled {
                d.noise(r, h, i == 1, &mut self.history[i])?
            }
            data.push(d)
        }
        if !coupled {
            for (i, d) in data.iter_mut().enumerate() {
                d.noise(r, h, false, &mut self.history[i])?
            }
        }
        for d in &mut data {
            if r.flag()? {
                for p in h.high.windows(2) {
                    d.tone[(p[0] + p[1]) / 2] = r.flag()?
                }
            }
        }
        for noise in [false, true] {
            let count = if noise {
                data[0].noise.len()
            } else {
                data[0].energy.len()
            };
            if coupled {
                for j in 0..count {
                    for k in h.high[0]..*h.high.last()? {
                        let a = if noise {
                            data[0].noise[j][k]
                        } else {
                            data[0].energy[j][k]
                        };
                        let b = if noise {
                            data[1].noise[j][k]
                        } else {
                            data[1].energy[j][k]
                        };
                        let sum = 2f64.powf(if noise { 7. - a } else { 7. + a });
                        let left = sum / (1. + 2f64.powf(12. - b));
                        if noise {
                            data[0].noise[j][k] = left;
                            data[1].noise[j][k] = sum - left
                        } else {
                            data[0].energy[j][k] = left;
                            data[1].energy[j][k] = sum - left
                        }
                    }
                }
            } else {
                for d in &mut data {
                    for row in if noise { &mut d.noise } else { &mut d.energy } {
                        for v in row {
                            *v = 2f64.powf(if noise { 6. - *v } else { 6. + *v })
                        }
                    }
                }
            }
        }
        if r.flag()? {
            let mut n = r.get(4)?;
            if n == 15 {
                n += r.get(8)?
            }
            let mut ext = r.clone();
            r.skip(n * 8)?;
            ext.end = r.pos;
            if nc == 1 && n > 0 && ext.get(2)? == 2 {
                self.stereo
                    .get_or_insert_with(Default::default)
                    .parse(&mut ext)?;
            }
        }
        Some(data)
    }
    /// Double the rate of one frame. Frames without usable data only pass
    /// through the filter banks. Returns whether a single channel became two.
    pub(super) fn apply(
        &mut self,
        data: Option<Vec<Data>>,
        core: &[[f32; 2]],
        pair: bool,
        spread: bool,
        half: bool,
    ) -> (Vec<[f32; 2]>, bool) {
        let nc = if pair { 2 } else { 1 };
        let band = if half { 32 } else { 64 };
        let mut pcm = vec![[0.; 2]; core.len() / 32 * band];
        let mut channels = vec![];
        for ch in 0..nc {
            let d = match (&self.header, &data) {
                (Some(h), Some(d)) => d.get(ch).map(|d| (h, d)),
                _ => None,
            };
            channels.push(match d {
                Some((h, d)) => self.banks[ch].render(h, d, ch, core),
                None => self.banks[ch].pass(ch, core),
            })
        }
        let mut stereo = false;
        if spread
            && nc == 1
            && let Some(ps) = &mut self.stereo
        {
            channels = ps.process(&channels[0]).into();
            stereo = true;
        }
        for (ch, slots) in channels.iter().enumerate() {
            for (slot, out) in slots.iter().zip(pcm.chunks_exact_mut(band)) {
                self.banks[ch].synthesis(slot, ch, out)
            }
        }
        (pcm, stereo)
    }
}
type Complex = [f64; 2];
type Slot = [Complex; 64];
fn phase(k: usize, n: usize, size: f64, shift: f64) -> Complex {
    let angle = PI * (k as f64 + 0.5) * (2. * n as f64 - shift) / size;
    [angle.cos(), angle.sin()]
}
static ANALYSIS: LazyLock<Vec<Vec<Complex>>> = LazyLock::new(|| {
    (0..32)
        .map(|k| (0..64).map(|n| phase(k, n, 64., 0.5)).collect())
        .collect()
});
static SYNTHESIS: LazyLock<Vec<Vec<Complex>>> = LazyLock::new(|| {
    (0..128)
        .map(|n| (0..64).map(|k| phase(k, n, 128., 255.)).collect())
        .collect()
});
static HALF: LazyLock<Vec<Vec<Complex>>> = LazyLock::new(|| {
    (0..64)
        .map(|n| (0..32).map(|k| phase(k, n, 64., 127.)).collect())
        .collect()
});
#[derive(Default)]
struct Bank {
    bw: Vec<f64>,
    mode: Vec<usize>,
    input: Vec<f64>,
    output: Vec<f64>,
    tail: Vec<Slot>,
    carry: Vec<Slot>,
    seed: usize,
    previous_tones: Vec<bool>,
    attack: bool,
    smoothing: std::collections::VecDeque<[[f64; 2]; 64]>,
    clock: usize,
}
fn mul([a, b]: Complex, [c, d]: Complex) -> Complex {
    [a * c - b * d, a * d + b * c]
}
fn conj([a, b]: Complex) -> Complex {
    [a, -b]
}
fn norm([a, b]: Complex) -> f64 {
    a * a + b * b
}
fn scale([a, b]: Complex, x: f64) -> Complex {
    [a * x, b * x]
}
fn sub([a, b]: Complex, [c, d]: Complex) -> Complex {
    [a - c, b - d]
}
// Fit two complex predictors to the previous two low-band time slots.
// Discard unstable solutions instead of amplifying an ill-conditioned band.
fn predict(slots: &[Slot], k: usize) -> [Complex; 2] {
    let corr = |i: usize, j: usize| -> Complex {
        let mut v = [0.; 2];
        for t in 2..slots.len() {
            let w = mul(conj(slots[t - i][k]), slots[t - j][k]);
            v[0] += w[0];
            v[1] += w[1]
        }
        v
    };
    let a = corr(1, 1)[0];
    let b = corr(2, 2)[0];
    let c = corr(1, 2);
    let p = corr(1, 0);
    let q = corr(2, 0);
    let det = a * b - norm(c) / 1.000001;
    if det <= 0. {
        return [[0.; 2]; 2];
    }
    let first = scale(sub(scale(p, b), mul(c, q)), 1. / det);
    let second = scale(sub(scale(q, a), mul(conj(c), p)), 1. / det);
    if norm(first) >= 16. || norm(second) >= 16. {
        [[0.; 2]; 2]
    } else {
        [first, second]
    }
}
impl Bank {
    fn analysis(&mut self, chunk: &[[f32; 2]], ch: usize) -> Slot {
        self.input.resize(320, 0.);
        self.input.copy_within(0..288, 32);
        for i in 0..32 {
            self.input[i] = chunk[31 - i][ch] as f64 * 32768.
        }
        let mut u = [0.; 64];
        for i in 0..320 {
            u[i % 64] += self.input[i] * WINDOW[2 * i]
        }
        let mut v = [[0.; 2]; 64];
        for (k, row) in ANALYSIS.iter().enumerate() {
            for (i, &[c, s]) in row.iter().enumerate() {
                v[k][0] += 2. * u[i] * c;
                v[k][1] += 2. * u[i] * s
            }
        }
        v
    }
    fn synthesis(&mut self, x: &Slot, ch: usize, pcm: &mut [[f32; 2]]) {
        if pcm.len() == 32 {
            // The lower half at the rate of the core.
            self.output.resize(640, 0.);
            self.output.copy_within(0..576, 64);
            for (o, row) in self.output.iter_mut().zip(&*HALF) {
                *o = row
                    .iter()
                    .zip(x)
                    .map(|(&[c, s], &[u, v])| c * u - s * v)
                    .sum::<f64>()
                    / 64.;
            }
            for (i, p) in pcm.iter_mut().enumerate() {
                let sample = (0..10)
                    .map(|k| self.output[64 * k + (k % 2) * 32 + i] * WINDOW[2 * (k * 32 + i)])
                    .sum::<f64>();
                p[ch] = (sample / 32768.) as f32
            }
            return;
        }
        self.output.resize(1280, 0.);
        self.output.copy_within(0..1152, 128);
        for (i, row) in SYNTHESIS.iter().enumerate() {
            self.output[i] = row
                .iter()
                .zip(x)
                .map(|(&[c, s], &[u, v])| c * u - s * v)
                .sum::<f64>()
                / 64.;
        }
        for i in 0..64 {
            let sample = (0..10)
                .map(|k| self.output[128 * k + (k % 2) * 64 + i] * WINDOW[k * 64 + i])
                .sum::<f64>();
            pcm[i][ch] = (sample / 32768.) as f32
        }
    }
    fn pass(&mut self, ch: usize, core: &[[f32; 2]]) -> Vec<Slot> {
        self.tail.resize(8, [[0.; 2]; 64]);
        let mut slots = std::mem::take(&mut self.tail);
        for p in core.as_chunks::<32>().0 {
            slots.push(self.analysis(p, ch))
        }
        self.tail = slots[32..].to_vec();
        let mut y = slots[2..].to_vec();
        // Nothing carries over from the last frame with an upper band.
        self.smoothing.clear();
        self.clock += 32;
        self.carry = y.split_off(32);
        y.extend_from_slice(&self.carry);
        y
    }
    fn render(&mut self, h: &Header, d: &Data, ch: usize, core: &[[f32; 2]]) -> Vec<Slot> {
        self.tail.resize(8, [[0.; 2]; 64]);
        let mut slots = std::mem::take(&mut self.tail);
        for p in core.as_chunks::<32>().0 {
            slots.push(self.analysis(p, ch))
        }
        self.tail = slots[32..].to_vec();
        let mut y = slots[2..].to_vec();
        let kx = h.high[0];
        let k2 = *h.high.last().unwrap();
        for s in &mut y {
            s[kx..].fill([0.; 2])
        }
        for (t, s) in self.carry.iter().take(d.grid.edges[0]).enumerate() {
            y[t] = *s
        }
        self.bw.resize(d.grid.inverse.len(), 0.);
        self.mode.resize(d.grid.inverse.len(), 0);
        for (i, &mode) in d.grid.inverse.iter().enumerate() {
            let target = match (self.mode[i], mode) {
                (1, 0) | (0, 1) => 0.6,
                (_, 0) => 0.,
                (_, 1) => 0.75,
                (_, 2) => 0.9,
                _ => 0.98,
            };
            let old = self.bw[i];
            let next = old + (target - old) * if target < old { 0.75 } else { 0.90625 };
            self.bw[i] = if next < 1. / 64. { 0. } else { next };
            self.mode[i] = mode
        }
        let predictors: Vec<_> = (0..kx).map(|k| predict(&slots, k)).collect();
        // Merge low-resolution borders and patch boundaries into limiter bands.
        let mut limits = vec![kx];
        if h.limiter != 0 {
            let spacing = [0., 1.327152, 1.185093, 1.119872][h.limiter];
            for k in kx + 1..k2 {
                let patch = h.source[k] != h.source[k - 1] + 1;
                if patch
                    || (h.low.contains(&k)
                        && k as f64 >= *limits.last().unwrap() as f64 * spacing
                        && k2 as f64 >= k as f64 * spacing)
                {
                    limits.push(k)
                }
            }
        }
        limits.push(k2);
        self.previous_tones.resize(64, false);
        for (env, range) in d.grid.edges.windows(2).enumerate() {
            let noise = &d.noise[usize::from(env >= d.grid.split)];
            let attack = d.grid.attack == Some(env) || env == 0 && self.attack;
            let mut power = [0.; 64];
            let mut tones = [false; 64];
            for k in kx..k2 {
                tones[k] =
                    d.tone[k] && (self.previous_tones[k] || env >= d.grid.attack.unwrap_or(0));
                let src = h.source[k];
                let bw = self.bw[h.noise.partition_point(|&v| v <= k) - 1];
                let [p, q] = predictors[src];
                for t in range[0]..range[1] {
                    y[t][k] = sub(
                        sub(slots[t + 2][src], scale(mul(p, slots[t + 1][src]), bw)),
                        scale(mul(q, slots[t][src]), bw * bw),
                    );
                    power[k] += norm(y[t][k]);
                }
                power[k] /= (range[1] - range[0]) as f64;
            }
            let mut params = [[0.; 2]; 64];
            let mut sine = [0.; 64];
            let bands = if d.grid.fine[env] { &h.high } else { &h.low };
            for pair in bands.windows(2) {
                let bins = pair[0]..pair[1];
                if !h.interp {
                    let avg = power[bins.clone()].iter().sum::<f64>() / bins.len() as f64;
                    power[bins.clone()].fill(avg)
                }
                let harmonic = tones[bins.clone()].contains(&true);
                for k in bins {
                    let e = d.energy[env][k].min(1e13);
                    let tonal = e / (1. + noise[k]);
                    let floor = tonal * noise[k];
                    let signal = if harmonic {
                        floor
                    } else if attack {
                        e
                    } else {
                        tonal
                    };
                    params[k] = [(signal / (1. + power[k])).sqrt(), floor.sqrt()];
                    if tones[k] {
                        sine[k] = tonal.sqrt()
                    }
                }
            }
            for pair in limits.windows(2) {
                let bins = pair[0]..pair[1];
                let target = bins
                    .clone()
                    .map(|k| d.energy[env][k].min(1e13))
                    .sum::<f64>();
                let current = power[bins.clone()].iter().sum::<f64>();
                let cap = [0.70794578, 1., 1.41253754, 1e10][h.gain]
                    * ((target + 1e-12) / (current + 1e-12)).sqrt();
                let mut actual = 0.;
                for k in bins.clone() {
                    let [g, q] = params[k];
                    if g > cap {
                        params[k] = [cap, q * cap / g]
                    }
                    actual += power[k] * params[k][0].powi(2) + sine[k] * sine[k];
                    if !attack && !tones[k] {
                        actual += params[k][1].powi(2)
                    }
                }
                let factor = ((target + 1e-12) / (actual + 1e-12)).sqrt().min(1.58489319);
                for k in bins {
                    params[k] = scale(params[k], factor);
                    sine[k] *= factor
                }
            }
            for t in range[0]..range[1] {
                self.smoothing.push_front(params);
                self.smoothing.truncate(5);
                let phase = (t + self.clock) % 4;
                for k in kx..k2 {
                    self.seed = (self.seed + 1) % 512;
                    let mut coeff = params[k];
                    if h.smooth && !attack {
                        coeff = [0.; 2];
                        for (i, w) in [
                            0.333333333,
                            0.301502832,
                            0.218169499,
                            0.115163834,
                            0.031830501,
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let old = self.smoothing[i.min(self.smoothing.len() - 1)][k];
                            for j in 0..2 {
                                coeff[j] += old[j] * w
                            }
                        }
                    }
                    y[t][k] = scale(y[t][k], coeff[0]);
                    if tones[k] {
                        let j = phase % 2;
                        y[t][k][j] += sine[k]
                            * if (phase / 2 + j * k) % 2 == 0 {
                                1.
                            } else {
                                -1.
                            };
                    } else if !attack {
                        for j in 0..2 {
                            y[t][k][j] += coeff[1] * super::qmf::NOISE[self.seed][j]
                        }
                    }
                }
            }
        }
        self.previous_tones.copy_from_slice(&d.tone);
        self.attack = d.grid.attack == Some(d.grid.fine.len());
        self.clock += 32;
        self.carry = y[32..].to_vec();
        y
    }
}
