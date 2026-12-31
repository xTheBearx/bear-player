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
mod header;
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
        self.read_header(r, rate)?;
        let h = self.header.as_ref()?;
        if r.flag()? {
            r.skip(nc * 4)?
        }
        let coupled = nc == 2 && r.flag()?;

        let grids = h.grids(r, nc, coupled)?;
        let mut data = h.read_data(r, grids, coupled, &mut self.history)?;
        h.balance(&mut data, coupled)?;
        self.extension(r, nc)?;
        Some(data)
    }
    fn read_header(&mut self, r: &mut Bits, rate: usize) -> Option<()> {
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

        Some(())
    }
    fn extension(&mut self, r: &mut Bits, nc: usize) -> Option<()> {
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

        Some(())
    }
}
impl Header {
    fn grids(&self, r: &mut Bits, nc: usize, coupled: bool) -> Option<Vec<Grid>> {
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
            for _ in 1..self.noise.len() {
                g.inverse.push(r.get(2)?)
            }
        }
        if coupled {
            grids[1].inverse = grids[0].inverse.clone()
        }

        Some(grids)
    }
    fn read_data(
        &self,
        r: &mut Bits,
        grids: Vec<Grid>,
        coupled: bool,
        history: &mut [History; 2],
    ) -> Option<Vec<Data>> {
        let mut data = vec![];
        for (i, g) in grids.into_iter().enumerate() {
            let mut d = Data::energy(r, self, g, coupled && i == 1, &mut history[i])?;
            if coupled {
                d.noise(r, self, i == 1, &mut history[i])?
            }
            data.push(d)
        }
        if !coupled {
            for (i, d) in data.iter_mut().enumerate() {
                d.noise(r, self, false, &mut history[i])?
            }
        }
        for d in &mut data {
            if r.flag()? {
                for p in self.high.windows(2) {
                    d.tone[(p[0] + p[1]) / 2] = r.flag()?
                }
            }
        }

        Some(data)
    }
    fn balance(&self, data: &mut [Data], coupled: bool) -> Option<()> {
        for noise in [false, true] {
            if coupled {
                let [left, right] = data else { return None };
                let range = self.high[0]..*self.high.last()?;
                for (a, b) in left.levels(noise).iter_mut().zip(right.levels(noise)) {
                    for k in range.clone() {
                        let sum = 2f64.powf(if noise { 7. - a[k] } else { 7. + a[k] });
                        a[k] = sum / (1. + 2f64.powf(12. - b[k]));
                        b[k] = sum - a[k];
                    }
                }
            } else {
                for d in &mut *data {
                    for v in d.levels(noise).iter_mut().flatten() {
                        *v = 2f64.powf(if noise { 6. - *v } else { 6. + *v });
                    }
                }
            }
        }
        Some(())
    }
}
impl Data {
    fn levels(&mut self, noise: bool) -> &mut [[f64; 64]] {
        if noise {
            &mut self.noise
        } else {
            &mut self.energy
        }
    }
}
impl Sbr {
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
}
mod render;

#[cfg(test)]
mod tests;
