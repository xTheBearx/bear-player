// MPEG-1/2/2.5 Layer III. Decode granules in bit-reservoir order, then apply
// stereo processing, hybrid synthesis and the 32-band polyphase bank.
use crate::{LIMIT, Media, bits::Bits, coeff::SYNTH};
use std::{f64::consts::PI, sync::LazyLock};
const LONG: [[usize; 23]; 9] = [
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
    [
        0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464,
        522, 576,
    ],
    [
        0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 114, 136, 162, 194, 232, 278, 332, 394, 464,
        540, 576,
    ],
    [
        0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464,
        522, 576,
    ],
    [
        0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464,
        522, 576,
    ],
    [
        0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464,
        522, 576,
    ],
    [
        0, 12, 24, 36, 48, 60, 72, 88, 108, 132, 160, 192, 232, 280, 336, 400, 476, 566, 568, 570,
        572, 574, 576,
    ],
];
const SHORT: [[usize; 14]; 9] = [
    [0, 4, 8, 12, 16, 22, 30, 40, 52, 66, 84, 106, 136, 192],
    [0, 4, 8, 12, 16, 22, 28, 38, 50, 64, 80, 100, 126, 192],
    [0, 4, 8, 12, 16, 22, 30, 42, 58, 78, 104, 138, 180, 192],
    [0, 4, 8, 12, 18, 24, 32, 42, 56, 74, 100, 132, 174, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 136, 180, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 134, 174, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 134, 174, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 134, 174, 192],
    [0, 8, 16, 24, 36, 52, 72, 96, 124, 160, 162, 164, 166, 192],
];
fn rate_index(b: &[u8]) -> Option<usize> {
    if *b.first()? != 255 || *b.get(1)? & 230 != 226 {
        return None;
    }
    let group = match b[1] >> 3 & 3 {
        3 => 0,
        2 => 1,
        0 => 2,
        _ => return None,
    };
    let idx = b.get(2)? >> 2 & 3;
    (idx < 3).then_some(group * 3 + idx as usize)
}
pub fn header(b: &[u8]) -> Option<(usize, usize)> {
    let i = rate_index(b)?;
    let rate = [44100, 48000, 32000][i % 3] >> (i / 3);
    let kb = if i < 3 {
        [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ]
    } else {
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]
    };
    let value = *kb.get((b[2] >> 4) as usize)?;
    (value > 0).then_some((
        rate,
        if i < 3 { 144000 } else { 72000 } * value / rate + (b[2] as usize >> 1 & 1),
    ))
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
            sc: b.get(if rate < 3 { 4 } else { 9 })?,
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
            i.split = [
                if i.kind == 2 {
                    if rate == 8 { 72 } else { 36 }
                } else if rate == 8 {
                    108
                } else if rate >= 3 {
                    54
                } else {
                    36
                },
                576,
            ]
        } else {
            i.books = [b.get(5)?, b.get(5)?, b.get(5)?];
            let a = b.get(4)? + 1;
            let c = a + 1 + b.get(3)?;
            i.split = [LONG[rate][a], LONG[rate][c.min(22)]]
        }
        i.pre = if rate < 3 { b.flag()? } else { i.sc >= 500 };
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
        let mut short = [[0; 3]; 13];
        if rate >= 3 {
            // ISO 13818-3 scalefactor_compress selects four mixed-radix lengths.
            let (mut packed, radix, counts) = match self.sc {
                0..=399 => (
                    self.sc,
                    [5, 5, 4, 4],
                    [[6, 5, 5, 5], [9, 9, 9, 9], [6, 9, 9, 9]],
                ),
                400..=499 => (
                    self.sc - 400,
                    [5, 5, 4, 1],
                    [[6, 5, 7, 3], [9, 9, 12, 6], [6, 9, 12, 6]],
                ),
                _ => (
                    self.sc - 500,
                    [4, 3, 1, 1],
                    [[11, 10, 0, 0], [18, 18, 0, 0], [15, 18, 0, 0]],
                ),
            };
            let mut widths = [0; 4];
            for j in (0..4).rev() {
                widths[j] = packed % radix[j];
                packed /= radix[j]
            }
            let layout = if self.kind != 2 {
                0
            } else if self.mixed {
                2
            } else {
                1
            };
            let mut values = [0; 36];
            let mut k = 0;
            for (n, width) in counts[layout].into_iter().zip(widths) {
                for _ in 0..n {
                    values[k] = r.get(width)?;
                    k += 1
                }
            }
            if layout == 0 {
                sf[..21].copy_from_slice(&values[..21])
            } else {
                if self.mixed {
                    sf[..6].copy_from_slice(&values[..6])
                }
                let mut k = if self.mixed { 6 } else { 0 };
                for row in &mut short[if self.mixed { 3 } else { 0 }..12] {
                    row.copy_from_slice(&values[k..k + 3]);
                    k += 3
                }
            }
        } else {
            let a = [0, 0, 0, 0, 3, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4][self.sc];
            let b = [0, 1, 2, 3, 0, 1, 2, 3, 1, 2, 3, 1, 2, 3, 2, 3][self.sc];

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
            if rate < 3 { 8 } else { 6 }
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
pub(super) struct Bank {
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
            let band = std::array::from_fn(|k| x[k * 18 + i]);
            samples[i * 32..i * 32 + 32].copy_from_slice(&self.synthesize(band));
        }
        samples
    }
    pub(super) fn synthesize(&mut self, x: [f64; 32]) -> [f32; 32] {
        let mut samples = [0.; 32];
        self.history.copy_within(0..960, 64);
        for j in 0..64 {
            self.history[j] = (0..32).map(|k| MATRIX[j][k] * x[k]).sum()
        }
        for j in 0..32 {
            let v: f64 = (0..16)
                .map(|k| self.history[k * 64 + (k % 2) * 32 + j] * SYNTH[k * 32 + j] as f64)
                .sum();
            samples[j] = (v / 65536.) as f32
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
    pub fn reset_signal(&mut self) {
        let bytes = std::mem::take(&mut self.reservoir);
        *self = Self::default();
        self.reservoir = bytes[bytes.len().saturating_sub(511)..].to_vec();
    }
    pub fn frame(&mut self, frame: &[u8], out: &mut Vec<[f32; 2]>) -> Option<()> {
        let rate = rate_index(frame)?;
        let granules = if rate < 3 { 2 } else { 1 };
        let mode = frame[3] >> 6;
        let nc = if mode == 3 { 1 } else { 2 };
        let joint = if mode == 1 { frame[3] >> 4 & 3 } else { 0 };
        if joint & 1 != 0 {
            return None;
        }
        let mut b = Bits::new(frame.get(if frame[1] & 1 == 0 { 6 } else { 4 }..)?);
        let back = b.get(if rate < 3 { 9 } else { 8 })?;
        b.skip(if rate >= 3 {
            nc
        } else if nc == 1 {
            5
        } else {
            3
        })?;
        let mut reuse = [0; 2];
        for v in &mut reuse[..if rate < 3 { nc } else { 0 }] {
            *v = b.get(4)?
        }
        let mut info = [[Info::default(); 2]; 2];
        for gr in &mut info[..granules] {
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
        for (g, group) in info.into_iter().take(granules).enumerate() {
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
    if crate::mp2::header(b).is_some() {
        return crate::mp2::decode(m, b);
    }
    if super::aac::header(b).is_some() {
        return super::aac::decode(m, b);
    }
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
