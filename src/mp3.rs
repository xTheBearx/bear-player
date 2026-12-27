// MPEG-1 Layer III. Decode granules in bit-reservoir order, then apply
// stereo processing, hybrid synthesis and the 32-band polyphase bank.
use crate::{LIMIT, Media, bits::Bits, coeff::SYNTH};
use std::{f64::consts::PI, sync::LazyLock};
const LONG: [[usize; 23]; 3] = [
    [
        0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 52, 62, 74, 90, 110, 134, 162, 196, 238, 288, 342,
        418, 576,
    ],
    [
        0, 4, 8, 12, 16, 20, 24, 30, 36, 42, 50, 60, 72, 88, 106, 128, 156, 190, 230, 276, 330,
        384, 576,
    ],
    [
        0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 54, 66, 82, 102, 126, 156, 194, 240, 296, 364, 448,
        550, 576,
    ],
];
const SHORT: [[usize; 14]; 3] = [
    [0, 4, 8, 12, 16, 22, 30, 40, 52, 66, 84, 106, 136, 192],
    [0, 4, 8, 12, 16, 22, 28, 38, 50, 64, 80, 100, 126, 192],
    [0, 4, 8, 12, 16, 22, 30, 42, 58, 78, 104, 138, 180, 192],
];
pub fn header(b: &[u8]) -> Option<(usize, usize)> {
    if *b.first()? != 255 || *b.get(1)? & 254 != 250 {
        return None;
    }
    let v = *b.get(2)? as usize;
    let rate = *[44100, 48000, 32000].get(v >> 2 & 3)?;
    let kb = *[
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ]
    .get(v >> 4)?;
    (kb > 0).then_some((rate, 144000 * kb / rate + (v >> 1 & 1)))
}
pub fn offset(b: &[u8]) -> Option<usize> {
    if !b.starts_with(b"ID3") {
        return Some(0);
    }
    let mut n = 0;
    for &v in b.get(6..10)? {
        if v >= 128 {
            return None;
        }
        n = n * 128 + v as usize
    }
    Some(10 + n)
}
#[derive(Default, Clone, Copy)]
struct Info {
    len: usize,
    pairs: usize,
    gain: i32,
    sc: usize,
    kind: usize,
    mixed: bool,
    books: [usize; 3],
    sub: [usize; 3],
    split: [usize; 2],
    pre: bool,
    scale: i32,
    quad: usize,
}
impl Info {
    fn parse(b: &mut Bits, rate: usize) -> Option<Self> {
        let mut i = Self {
            len: b.get(12)?,
            pairs: b.get(9)?,
            gain: b.get(8)? as i32 - 210,
            sc: b.get(4)?,
            ..Default::default()
        };
        if i.pairs > 288 {
            return None;
        }
        if b.flag()? {
            i.kind = b.get(2)?;
            if i.kind == 0 {
                return None;
            }
            i.mixed = b.flag()?;
            i.books = [b.get(5)?, b.get(5)?, 0];
            i.sub = [b.get(3)?, b.get(3)?, b.get(3)?];
            i.split = [36, 576]
        } else {
            i.books = [b.get(5)?, b.get(5)?, b.get(5)?];
            let a = b.get(4)? + 1;
            let c = a + 1 + b.get(3)?;
            i.split = [LONG[rate][a], LONG[rate][c.min(22)]]
        }
        i.pre = b.flag()?;
        i.scale = if b.flag()? { 4 } else { 2 };
        i.quad = b.get(1)? + 15;
        Some(i)
    }
    fn spectral(
        &self,
        r: &mut Bits,
        rate: usize,
        sf: &mut [usize; 23],
        reuse: usize,
    ) -> Option<[f64; 576]> {
        let a = [0, 0, 0, 0, 3, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4][self.sc];
        let b = [0, 1, 2, 3, 0, 1, 2, 3, 1, 2, 3, 1, 2, 3, 2, 3][self.sc];
        let mut short = [[0; 3]; 13];
        if self.kind == 2 {
            if self.mixed {
                for v in &mut sf[..8] {
                    *v = r.get(a)?
                }
            }
            for j in if self.mixed { 3 } else { 0 }..12 {
                for v in &mut short[j] {
                    *v = r.get(if j < 6 { a } else { b })?
                }
            }
        } else {
            for (j, (start, end)) in [(0, 6), (6, 11), (11, 16), (16, 21)]
                .into_iter()
                .enumerate()
            {
                if reuse & (8 >> j) == 0 {
                    for v in &mut sf[start..end] {
                        *v = r.get(if j < 2 { a } else { b })?
                    }
                }
            }
        }
        let mut q = [0i32; 576];
        let mut n = 0;
        for _ in 0..self.pairs {
            let id = self.books[self.split.partition_point(|&k| k <= n)];
            if id != 0 {
                let (book, extra) = match id {
                    1..=3 => (id - 1, 0),
                    5..=13 => (id - 2, 0),
                    15 => (12, 0),
                    16..=23 => (13, [1, 2, 3, 4, 6, 8, 10, 13][id - 16]),
                    24..=31 => (14, [4, 5, 6, 7, 8, 9, 11, 13][id - 24]),
                    _ => return None,
                };
                let code = r.code(book)?;
                for (j, mut v) in [code >> 4, code & 15].into_iter().enumerate() {
                    if v == 15 {
                        v += r.get(extra)?
                    }
                    q[n + j] = if v != 0 && r.flag()? {
                        -(v as i32)
                    } else {
                        v as i32
                    }
                }
            }
            n += 2
        }
        'quad: while n <= 572 && r.pos < r.end {
            let Some(v) = r.code(self.quad) else { break };
            let mut tmp = [0; 4];
            for j in 0..4 {
                if v & (8 >> j) != 0 {
                    let Some(neg) = r.flag() else { break 'quad };
                    tmp[j] = if neg { -1 } else { 1 }
                }
            }
            q[n..n + 4].copy_from_slice(&tmp);
            n += 4
        }
        let mut x = [0.; 576];
        let mut k = 0;
        let mut band = |start: usize, end: usize, step: usize, g: i32| {
            let factor = 2f64.powf(g as f64 / 4.);
            for i in (start..end).step_by(step) {
                let v = q[k] as f64;
                x[i] = v.signum() * v.abs().powf(4. / 3.) * factor;
                k += 1
            }
        };
        for j in 0..if self.kind != 2 {
            22
        } else if self.mixed {
            8
        } else {
            0
        } {
            let pre = if self.pre {
                [
                    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0,
                ][j]
            } else {
                0
            };
            band(
                LONG[rate][j],
                LONG[rate][j + 1],
                1,
                self.gain - self.scale * (sf[j] + pre) as i32,
            )
        }
        if self.kind == 2 {
            for j in if self.mixed { 3 } else { 0 }..13 {
                for w in 0..3 {
                    band(
                        SHORT[rate][j] * 3 + w,
                        SHORT[rate][j + 1] * 3,
                        3,
                        self.gain - 8 * self.sub[w] as i32 - self.scale * short[j][w] as i32,
                    )
                }
            }
        }
        Some(x)
    }
}
struct Bank {
    over: [f64; 576],
    history: [f64; 1024],
}
impl Default for Bank {
    fn default() -> Self {
        Self {
            over: [0.; 576],
            history: [0.; 1024],
        }
    }
}
static MATRIX: LazyLock<[[f64; 32]; 64]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        std::array::from_fn(|k| ((16 + i) as f64 * (2 * k + 1) as f64 * PI / 64.).cos())
    })
});
fn imdct<const N: usize>(x: &[f64], stride: usize) -> [f64; N] {
    std::array::from_fn(|i| {
        let angle = PI / N as f64 * (i as f64 + 0.5 + N as f64 / 4.);
        (0..N / 2)
            .map(|k| x[k * stride] * (angle * (2 * k + 1) as f64).cos())
            .sum()
    })
}
impl Bank {
    fn render(&mut self, mut x: [f64; 576], g: Info) -> [f32; 576] {
        for block in 1..if g.kind != 2 {
            32
        } else if g.mixed {
            2
        } else {
            1
        } {
            for (j, c) in [
                -0.6f64, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037,
            ]
            .into_iter()
            .enumerate()
            {
                let i = block * 18 - 1 - j;
                let k = block * 18 + j;
                let s = (1. + c * c).sqrt();
                (x[i], x[k]) = ((x[i] - x[k] * c) / s, (x[k] + x[i] * c) / s)
            }
        }
        let mut samples = [0.; 576];
        for block in 0..32 {
            let p = block * 18;
            let mut u = [0.; 36];
            let mode = if g.mixed && block < 2 { 0 } else { g.kind };
            if mode == 2 {
                for w in 0..3 {
                    for (i, v) in imdct::<12>(&x[p + w..], 3).into_iter().enumerate() {
                        u[6 + 6 * w + i] += v * (PI / 12. * (i as f64 + 0.5)).sin()
                    }
                }
            } else {
                for (i, v) in imdct::<36>(&x[p..], 1).into_iter().enumerate() {
                    let j = if mode == 3 { 35 - i } else { i };
                    u[i] = v * match (mode, j) {
                        (1 | 3, 18..=23) => 1.,
                        (1 | 3, 24..=29) => (PI / 12. * (j as f64 - 17.5)).sin(),
                        (1 | 3, 30..) => 0.,
                        _ => (PI / 36. * (i as f64 + 0.5)).sin(),
                    }
                }
            }
            for i in 0..18 {
                x[p + i] = (u[i] + self.over[p + i]) * if i & block & 1 != 0 { -1. } else { 1. };
                self.over[p + i] = u[i + 18]
            }
        }
        for i in 0..18 {
            self.history.copy_within(0..960, 64);
            for j in 0..64 {
                self.history[j] = (0..32).map(|k| MATRIX[j][k] * x[k * 18 + i]).sum()
            }
            for j in 0..32 {
                let v: f64 = (0..16)
                    .map(|k| self.history[k * 64 + (k % 2) * 32 + j] * SYNTH[k * 32 + j] as f64)
                    .sum();
                samples[i * 32 + j] = (v / 65536.) as f32
            }
        }
        samples
    }
}
#[derive(Default)]
pub struct Decoder {
    banks: [Bank; 2],
    reservoir: Vec<u8>,
}
impl Decoder {
    pub fn frame(&mut self, frame: &[u8], out: &mut Vec<[f32; 2]>) -> Option<()> {
        let rate = (frame[2] >> 2 & 3) as usize;
        let mode = frame[3] >> 6;
        let nc = if mode == 3 { 1 } else { 2 };
        let joint = if mode == 1 { frame[3] >> 4 & 3 } else { 0 };
        if joint & 1 != 0 {
            return None;
        }
        let mut b = Bits::new(frame.get(if frame[1] & 1 == 0 { 6 } else { 4 }..)?);
        let back = b.get(9)?;
        b.skip(if nc == 1 { 5 } else { 3 })?;
        let mut reuse = [0; 2];
        for v in &mut reuse[..nc] {
            *v = b.get(4)?
        }
        let mut info = [[Info::default(); 2]; 2];
        for gr in &mut info {
            for i in &mut gr[..nc] {
                *i = Info::parse(&mut b, rate)?
            }
        }
        let old = self.reservoir.len();
        self.reservoir.extend_from_slice(&b.data[b.pos / 8..]);
        if back > old {
            self.reservoir
                .drain(..self.reservoir.len().saturating_sub(511));
            return None;
        }
        let mut r = Bits::new(&self.reservoir[old - back..]);
        let mut sf = [[0; 23]; 2];
        for (g, group) in info.into_iter().enumerate() {
            let mut spectra = [[0.; 576]; 2];
            for ch in 0..nc {
                let end = r.pos + group[ch].len;
                if end > r.data.len() * 8 {
                    return None;
                }
                r.end = end;
                spectra[ch] = group[ch].spectral(
                    &mut r,
                    rate,
                    &mut sf[ch],
                    if g == 0 { 0 } else { reuse[ch] },
                )?;
                r.pos = end
            }
            if joint == 2 {
                for i in 0..576 {
                    let (a, b) = (spectra[0][i], spectra[1][i]);
                    spectra[0][i] = (a + b) / 2f64.sqrt();
                    spectra[1][i] = (a - b) / 2f64.sqrt()
                }
            }
            let l = self.banks[0].render(spectra[0], group[0]);
            let h = if nc == 1 {
                l
            } else {
                self.banks[1].render(spectra[1], group[1])
            };
            out.extend(l.into_iter().zip(h).map(|(a, b)| [a, b]))
        }
        self.reservoir
            .drain(..self.reservoir.len().saturating_sub(511));
        Some(())
    }
}
pub fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
    let mut b = b.get(offset(b)?..)?;
    let mut d = Decoder::default();
    while !b.is_empty() && !b.starts_with(b"TAG") {
        let (rate, len) = header(b)?;
        if !m.samples.is_empty() && m.rate != rate as u32 || m.samples.len() + 1152 > LIMIT / 8 {
            return None;
        }
        m.rate = rate as u32;
        d.frame(b.get(..len)?, &mut m.samples)?;
        b = &b[len..]
    }
    Some(())
}
