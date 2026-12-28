// MPEG-1/2/2.5 Layer III. Decode granules in bit-reservoir order, then apply
// stereo processing, hybrid synthesis and the 32-band polyphase bank.
use crate::{Media, bits::Bits, coeff::SYNTH};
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
/// Rate and padding of a free format header, which omits its bitrate.
pub(super) fn free(b: &[u8]) -> Option<(usize, usize)> {
    let i = rate_index(b)?;
    let v = *b.get(2)?;
    (v >> 4 == 0).then_some((
        [44100, 48000, 32000][i % 3] >> (i / 3),
        (v >> 1 & 1) as usize,
    ))
}
/// Samples to drop at both ends if this frame is an encoder's index instead
/// of sound. The decoder itself delays its output by 529 samples.
pub(super) fn gapless(frame: &[u8]) -> Option<(usize, usize)> {
    let side = match (rate_index(frame)? < 3, frame[3] >> 6 == 3) {
        (true, false) => 32,
        (false, true) => 9,
        _ => 17,
    };
    if frame.get(36..40)? == b"VBRI" {
        return Some((0, 0));
    }
    let b = frame.get(4 + side + if frame[1] & 1 == 0 { 2 } else { 0 }..)?;
    let b = match b.get(..4)? {
        b"Xing" | b"Info" => b,
        _ => frame.get(4 + side..)?,
    };
    if !matches!(b.get(..4)?, b"Xing" | b"Info") {
        return None;
    }
    let flags = b.get(7)?;
    let at = 8 + [4, 4, 100, 4]
        .into_iter()
        .enumerate()
        .map(|(i, n)| if flags >> i & 1 != 0 { n } else { 0 })
        .sum::<usize>();
    let known = b
        .get(at..at + 4)
        .is_some_and(|v| matches!(v, b"LAME" | b"Lavf" | b"Lavc" | b"GOGO" | b"L3.9"));
    let (Some(v), true) = (b.get(at + 21..at + 24), known) else {
        return Some((0, 0));
    };
    let delay = (v[0] as usize) << 4 | v[1] as usize >> 4;
    let padding = (v[1] as usize & 15) << 8 | v[2] as usize;
    Some((delay + 529, padding.saturating_sub(529)))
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
    // A footer repeats the header.
    Some(10 + n + if b.get(5)? & 16 != 0 { 10 } else { 0 })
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
        short: &mut [[usize; 3]; 13],
        reuse: usize,
        intensity: bool,
    ) -> Option<[f64; 576]> {
        if reuse == 0 {
            *short = [[0; 3]; 13];
        }
        if rate >= 3 {
            // ISO 13818-3 scalefactor_compress selects four mixed-radix lengths.
            let (mut packed, radix, counts) = match self.sc {
                // The right channel of an intensity pair holds positions.
                v if intensity => match v / 2 {
                    v @ 0..=179 => (
                        6 * v,
                        [5, 6, 6, 6],
                        [[7, 7, 7, 0], [12, 12, 12, 0], [6, 15, 12, 0]],
                    ),
                    v @ 180..=243 => (
                        4 * (v - 180),
                        [4, 4, 4, 4],
                        [[6, 6, 6, 3], [12, 9, 9, 6], [6, 12, 9, 6]],
                    ),
                    v => (
                        (v - 244) * 4,
                        [4, 3, 2, 2],
                        [[8, 8, 5, 0], [15, 12, 9, 0], [6, 18, 9, 0]],
                    ),
                },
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
                    // The largest value marks a band without a position.
                    if intensity && width > 0 && values[k] == (1 << width) - 1 {
                        values[k] = NOWHERE
                    }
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
        'pairs: for _ in 0..self.pairs {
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
                // Damaged granules may exceed their length. Keep the rest.
                let Some(code) = r.code(book) else {
                    break;
                };
                for (j, mut v) in [code >> 4, code & 15].into_iter().enumerate() {
                    if v == 15 {
                        let Some(more) = r.get(extra) else {
                            break 'pairs;
                        };
                        v += more
                    }
                    let Some(negative) = (if v == 0 { Some(false) } else { r.flag() }) else {
                        break 'pairs;
                    };
                    q[n + j] = if negative { -(v as i32) } else { v as i32 }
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
                self.gain - self.scale * (sf[j].min(64) + pre) as i32,
            )
        }
        if self.kind == 2 {
            for j in if self.mixed { 3 } else { 0 }..13 {
                for w in 0..3 {
                    band(
                        SHORT[rate][j] * 3 + w,
                        SHORT[rate][j + 1] * 3,
                        3,
                        self.gain
                            - 8 * self.sub[w] as i32
                            - self.scale * short[j][w].min(64) as i32,
                    )
                }
            }
        }
        Some(x)
    }
}
const NOWHERE: usize = usize::MAX;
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
// Windowed inverse transforms: one row per output sample for the normal,
// start and stop shapes, then the short window.
type Long = [[f64; 18]; 36];
static HYBRID: LazyLock<[Long; 3]> = LazyLock::new(|| {
    std::array::from_fn(|mode| {
        std::array::from_fn(|i| {
            let j = if mode == 2 { 35 - i } else { i };
            let w = match (mode, j) {
                (1 | 2, 18..=23) => 1.,
                (1 | 2, 24..=29) => (PI / 12. * (j as f64 - 17.5)).sin(),
                (1 | 2, 30..) => 0.,
                _ => (PI / 36. * (i as f64 + 0.5)).sin(),
            };
            std::array::from_fn(|k| w * cosine(36, i, k))
        })
    })
});
static BRIEF: LazyLock<[[f64; 6]; 12]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let w = (PI / 12. * (i as f64 + 0.5)).sin();
        std::array::from_fn(|k| w * cosine(12, i, k))
    })
});
fn cosine(n: usize, i: usize, k: usize) -> f64 {
    (PI / n as f64 * (i as f64 + 0.5 + n as f64 / 4.) * (2 * k + 1) as f64).cos()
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
            let line = &x[p..p + 18];
            if line.iter().all(|&v| v == 0.) {
                // Silent subbands only continue the previous overlap.
            } else if mode == 2 {
                for w in 0..3 {
                    for (i, row) in BRIEF.iter().enumerate() {
                        u[6 + 6 * w + i] += (0..6).map(|k| line[3 * k + w] * row[k]).sum::<f64>();
                    }
                }
            } else {
                for (u, row) in u.iter_mut().zip(&HYBRID[[0, 1, 0, 2][mode]]) {
                    *u = line.iter().zip(row).map(|(a, b)| a * b).sum()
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
        // Subbands above the encoder's lowpass are silent.
        let used = x.iter().rposition(|&v| v != 0.).map_or(0, |i| i + 1);
        for (h, row) in self.history.iter_mut().zip(&*MATRIX) {
            *h = row[..used].iter().zip(&x).map(|(a, b)| a * b).sum()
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
        // Streams cut out of longer ones begin without their reservoir.
        let lost = back > old;
        let mut r = Bits::new(&self.reservoir[old.saturating_sub(back)..]);
        let mut sf = [[0; 23]; 2];
        let mut short = [[[0; 3]; 13]; 2];
        for (g, group) in info.into_iter().take(granules).enumerate() {
            let mut spectra = [[0.; 576]; 2];
            for ch in 0..nc {
                let end = r.pos + group[ch].len;
                if lost || end > r.data.len() * 8 {
                    r.pos = end;
                    continue;
                }
                r.end = end;
                // A damaged granule is silent.
                spectra[ch] = group[ch]
                    .spectral(
                        &mut r,
                        rate,
                        &mut sf[ch],
                        &mut short[ch],
                        if g == 0 { 0 } else { reuse[ch] },
                        rate >= 3 && ch == 1 && joint & 1 != 0,
                    )
                    .unwrap_or([0.; 576]);
                r.pos = end
            }
            if joint != 0 {
                stereo(&mut spectra, &group[1], rate, joint, &sf[1], &short[1])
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
    crate::packets::decode(m, b)
}
// Middle/side and intensity stereo. Intensity applies above the last band in
// which the right channel has a spectrum of its own.
fn stereo(
    x: &mut [[f64; 576]; 2],
    g: &Info,
    rate: usize,
    joint: u8,
    long: &[usize; 23],
    short: &[[usize; 3]; 13],
) {
    let middle = joint & 2 != 0;
    // Start, end, step, scalefactor and window of each band.
    let mut bands = Vec::with_capacity(39);
    let mixed = match (g.kind, g.mixed) {
        (2, true) => {
            if rate < 3 {
                8
            } else {
                6
            }
        }
        (2, false) => 0,
        _ => 22,
    };
    for j in 0..mixed {
        bands.push((LONG[rate][j], LONG[rate][j + 1], 1, long[j], 0));
    }
    if g.kind == 2 {
        for j in if g.mixed { 3 } else { 0 }..13 {
            for w in 0..3 {
                let (a, b) = (SHORT[rate][j] * 3 + w, SHORT[rate][j + 1] * 3);
                bands.push((a, b, 3, short[j][w], w));
            }
        }
    }
    let mut top = [None; 3];
    if joint & 1 != 0 {
        for (i, &(a, b, step, _, w)) in bands.iter().enumerate() {
            if (a..b).step_by(step).any(|k| x[1][k] != 0.) {
                top[w] = Some(i)
            }
        }
        if mixed > 0 {
            top = [top.into_iter().max().flatten(); 3];
        }
        // The last band repeats the position of its neighbour.
        let n = if g.kind == 2 { 3 } else { 1 };
        for w in 0..n {
            let last = bands.len() - n + w;
            bands[last].3 = if top[w] >= Some(last - n) {
                if rate < 3 { 3 } else { 0 }
            } else {
                bands[last - n].3
            };
        }
    }
    for (i, (a, b, step, position, w)) in bands.into_iter().enumerate() {
        let intense = joint & 1 != 0 && top[w].is_none_or(|t| i > t);
        let gains = if !intense || position == NOWHERE || rate < 3 && position >= 7 {
            None
        } else if rate < 3 {
            // tan(position * 15 degrees)
            let (s, c) = (position as f64 * PI / 12.).sin_cos();
            Some([s / (s + c), c / (s + c)])
        } else {
            let k = 2f64.powf(-0.25 * (position.div_ceil(2) << (g.sc & 1)) as f64);
            Some(if position % 2 == 1 { [k, 1.] } else { [1., k] })
        };
        for k in (a..b).step_by(step) {
            let (l, r) = (x[0][k], x[1][k]);
            if let Some([a, b]) = gains {
                x[0][k] = l * a;
                x[1][k] = l * b;
            } else if middle {
                x[0][k] = (l + r) * std::f64::consts::FRAC_1_SQRT_2;
                x[1][k] = (l - r) * std::f64::consts::FRAC_1_SQRT_2;
            }
        }
    }
}
#[test]
fn encoder_delay() {
    let mut f = vec![0xff, 0xfb, 0x90, 0x40];
    f.resize(36, 0);
    f.extend(b"Info\0\0\0\x0f");
    f.resize(f.len() + 112, 0);
    f.extend(b"LAME3.100");
    f.resize(f.len() + 12, 0);
    f.extend([0x24, 0x04, 0x64]);
    // 576 samples of delay and 1124 of padding.
    assert_eq!(gapless(&f), Some((576 + 529, 1124 - 529)));
    f[36] = b'x';
    assert_eq!(gapless(&f), None);
    f[36..40].copy_from_slice(b"VBRI");
    assert_eq!(gapless(&f), Some((0, 0)));
}
#[test]
fn intensity_positions() {
    let g = Info::default();
    let mut long = [0; 23];
    long[21] = 6;
    let mut x = [[0.; 576]; 2];
    x[0][0] = 1.;
    x[0][400] = 1.;
    x[1][0] = 0.5;
    stereo(&mut x, &g, 0, 3, &long, &[[0; 3]; 13]);
    assert!((x[0][0] - 1.5 / 2f64.sqrt()).abs() < 1e-9);
    // Position zero belongs to the right channel alone.
    assert_eq!((x[0][400], x[1][400]), (0., 1.));
}
