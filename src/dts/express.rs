// DTS Express, the low bit rate coder: tones, a residual in 32 bands of 128
// samples and a coded low frequency channel. Unlike all other parts, it stores
// numbers with the lowest bit first.
use super::{
    bits::{self, Book},
    core::Sound,
    substream::RATES,
};
use crate::bits::Bits;
use std::{f64::consts::PI, sync::LazyLock};
const SYNC: usize = 0x0a801921;
/// Channels with sound of their own and the most that a stream can describe.
const CHANNELS: usize = 6;
const TOTAL: usize = 32;
const BANDS: usize = 32;
/// Samples of a band in a frame, and those kept from the previous one.
const TIMES: usize = 128;
const PAST: usize = 8;
const TONES: usize = 512;
/// The loudest step of the amplitude scale.
const LOUD: usize = 56;
/// Prefix codes.
const GROUPS: usize = 0;
const TONE_SCALE: usize = 5;
const TONE_LEVEL: usize = 6;
const TONE_PHASE: usize = 7;
const FIRST_SCALE: usize = 8;
const DISTANCE: usize = 9;
const SCALE: usize = 10;
const AVERAGE: usize = 11;
const IMAGE: usize = 12;
const FINE: usize = 13;
const COARSE: usize = 14;
const LEVEL: usize = 15;
/// Distances between tones, to which further bits are added.
const JUMPS: [u16; 44] = [
    0, 1, 2, 3, 4, 6, 8, 10, 12, 16, 20, 24, 28, 36, 44, 52, 60, 76, 92, 108, 124, 156, 188, 220,
    252, 316, 380, 444, 508, 636, 764, 892, 1020, 1276, 1532, 1788, 2044, 2556, 3068, 3580, 4092,
    5116, 6140, 7164,
];
const PHASES: [u8; 8] = [224, 96, 160, 32, 96, 224, 32, 160];
/// Bands where the parts of the first grid begin, and those which decide
/// whether a part of the first or second grid serves both channels.
const STARTS: [usize; 11] = [0, 1, 2, 3, 4, 6, 9, 13, 18, 24, 31];
const FIRST: [usize; 11] = [0, 1, 2, 3, 4, 6, 7, 10, 14, 19, 26];
const SECOND: [usize; 3] = [4, 10, 18];
/// Order of quantizers by the band with most energy.
const ORDER: [[usize; 8]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [1, 0, 2, 3, 4, 5, 6, 7],
    [3, 1, 0, 2, 4, 5, 6, 7],
    [1, 2, 3, 0, 4, 5, 6, 7],
    [1, 2, 5, 3, 0, 4, 6, 7],
    [1, 2, 2, 5, 3, 0, 4, 6],
    [1, 2, 2, 6, 5, 3, 0, 4],
    [1, 2, 2, 6, 5, 4, 0, 3],
];
const LEVELS: [f32; 8] = [-1., -0.625, -0.291_666_67, 0., 0.25, 0.5, 0.75, 1.];
/// Coefficients of the bank that divides each band in four.
const WINDOW: [f32; 4] = [0.022810893, 0.41799772, 0.9084481, 0.9997398];
const TURNS: [f32; 4] = [0.068974845, 0.34675997, 0.2939689, 0.19642374];
const ALIAS: [f32; 2] = [0.30865827, 0.038060233];
/// Recursive filters which interpolate the low frequency channel.
const LOW: [[f32; 4]; 5] = [
    [-0.98618466, 1.986126, 1., -1.984051],
    [-0.9888315, 1.9887193, 1., -1.9979848],
    [-0.99252087, 1.9923381, 1., -1.9990897],
    [-0.9959169, 1.9956781, 1., -1.9993745],
    [-0.99872285, 1.998455, 1., -1.9994639],
];
/// The larger tables in express.bin.
struct Tables {
    /// Spectrum of a tone by its distance from the centre of a line.
    shapes: Vec<[f32; 11]>,
    window: Vec<f32>,
    /// Steps of the low frequency channel with six and four bits.
    steps: [Vec<f32>; 2],
    levels: Vec<f32>,
    images: Vec<f32>,
    envelope: Vec<f32>,
    weights: Vec<[i32; BANDS]>,
    predictors: [f32; 16],
    cosines: [f32; 256],
}
static TABLES: LazyLock<Tables> = LazyLock::new(|| {
    let (b, weights) = include_bytes!("express.bin").split_at(848 * 4);
    let v: Vec<f32> = b
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| f32::from_le_bytes([w[0], w[1], w[2], w[3]]))
        .collect();
    Tables {
        shapes: v[..352].as_chunks::<11>().0.to_vec(),
        window: v[352..480].to_vec(),
        steps: [v[480..624].to_vec(), v[624..725].to_vec()],
        levels: v[725..782].to_vec(),
        images: v[782..816].to_vec(),
        envelope: v[816..].to_vec(),
        weights: weights
            .as_chunks::<BANDS>()
            .0
            .iter()
            .map(|c| std::array::from_fn(|i| c[i] as i32))
            .collect(),
        predictors: std::array::from_fn(|i| {
            let i = i as f64 - 8.;
            (i * PI / if i < 0. { 17. } else { 15. }).sin() as f32
        }),
        cosines: std::array::from_fn(|i| (i as f64 * PI / 128.).cos() as f32),
    }
});
/// Reader of numbers with the lowest bit first. Zeros follow the end.
struct Low<'a> {
    data: &'a [u8],
    pos: usize,
}
impl<'a> Low<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    fn word(&self) -> u32 {
        let rest = self.data.get(self.pos / 8..).unwrap_or_default();
        let mut b = [0; 8];
        let n = rest.len().min(8);
        b[..n].copy_from_slice(&rest[..n]);
        (u64::from_le_bytes(b) >> (self.pos % 8)) as u32
    }
    /// Up to 24 bits.
    fn get(&mut self, n: usize) -> usize {
        let v = self.word() & ((1 << n) - 1);
        self.pos += n;
        v as usize
    }
    fn flag(&mut self) -> bool {
        self.get(1) > 0
    }
    fn left(&self) -> isize {
        self.data.len() as isize * 8 - self.pos as isize
    }
    /// Whether fewer bits are left, which are then of no use.
    fn short(&mut self, n: isize) -> bool {
        let left = self.left();
        if (0..n).contains(&left) {
            self.pos = self.data.len() * 8
        }
        left < n
    }
    /// A value of a prefix code or a rare one after an escape.
    fn code(&mut self, book: usize) -> i32 {
        static BOOKS: LazyLock<Vec<&Book>> = LazyLock::new(|| (0..16).map(bits::express).collect());
        let (value, n) = BOOKS[book].find(self.word().reverse_bits());
        self.pos += n;
        if value >= 0 {
            return value;
        }
        let n = self.get(3) + 1;
        self.get(n) as i32
    }
}
#[derive(Clone, Copy, Default)]
struct Tone {
    line: u8,
    /// Distance from the centre of the line in 32nds.
    offset: u8,
    turn: u8,
    level: [u8; CHANNELS],
    phase: [u8; CHANNELS],
}
/// What the header sets for all following frames.
#[derive(Clone, Copy, Default, PartialEq)]
struct Setup {
    rate: u32,
    mask: usize,
    low: bool,
    /// Decoded channels and those which the stream describes.
    channels: usize,
    total: usize,
    /// Logarithm of the band count over eight: of the filter bank and of the
    /// bands that the stream has.
    range: usize,
    limited: usize,
    bands: usize,
    /// The third grid has only averages from here on.
    plain: usize,
    /// Bands between which a pair may have only one channel.
    mono: usize,
    pair: usize,
    /// Loudness of noise.
    noise: f32,
}
impl Setup {
    fn read(b: &mut Bits) -> Option<Self> {
        let code = b.get(8)?;
        let rate = *RATES.get(code)?;
        let low = |b: &mut Bits| Some(b.get(8)? | b.get(8)? << 8);
        let mask = low(b)?;
        let version = low(b)?;
        let flags = b.get(8)?;
        if rate > 48000 || mask & 7 == 0 || version >> 8 != 8 || flags & 0x40 != 0 {
            return None;
        }
        let high = b.get(8)?;
        let original = low(b)? | (high & 15) << 16;
        let scaled = low(b)? | (high >> 4) << 16;
        let mut setup = Self::streams(rate, mask, flags, scaled);
        setup.band_layout(flags, code, original)?;
        if flags & 0x20 != 0 {
            setup.downmix()?;
        }
        Some(setup)
    }

    fn streams(rate: u32, mask: usize, flags: usize, scaled: usize) -> Self {
        let pairs = mask & 0xae66;
        let total = (mask & !8).count_ones() as usize + pairs.count_ones() as usize;
        // Loudness uses the original channel count before downmixing.
        let share = scaled / total;
        Self {
            rate,
            mask,
            total,
            channels: total.min(CHANNELS),
            // The low frequency filter requires 48 kHz.
            low: flags & 2 != 0 && rate == 48000,
            noise: 0.85 + (share.clamp(14000, 32000) - 14000) as f32 / 120000.,
            ..Self::default()
        }
    }

    fn band_layout(&mut self, flags: usize, code: usize, original: usize) -> Option<()> {
        let limit = match flags & 0x1c {
            0x14 => 0,
            0x08 => 1,
            0x10 => 2,
            _ => return None,
        };
        let range = [0, 1, 2, 3, 4, 1, 2, 3, 4, 4, 0, 1, 2, 3, 4, 4][code];
        let limited = usize::checked_sub(range, limit)?;
        let half = (self.rate as usize >> limit) / 2;
        let bands = 8 << limited;
        let plain = match original / (self.total + 2) {
            44000.. => 24000,
            25000.. => 18000,
            _ => 16000,
        };
        let part = |rate: usize| (bands * rate / half).min(bands);
        self.range = range;
        self.limited = limited;
        self.bands = bands;
        self.plain = part(plain);
        self.mono = part(2000);
        self.pair = part(14000);
        Some(())
    }

    /// A downmix comes before all other channels.
    fn downmix(&mut self) -> Option<()> {
        if !(3..=TOTAL - 2).contains(&self.total) {
            return None;
        }
        self.total += 2;
        self.channels = 2;
        self.mask = 2;
        self.low = false;
        Some(())
    }

    /// Factor of random numbers in a band.
    fn noise(&self, band: usize) -> f32 {
        let part = match band {
            0 | 1 => 0.,
            2..5 => (band - 1) as f32 * 0.25,
            _ => 1.,
        };
        part * 0.785 * self.noise / i32::MAX as f32
    }
}
/// The residual of a channel.
struct Channel {
    /// Samples by band after the last ones of the previous frame.
    times: Vec<[f32; PAST + TIMES]>,
    overlap: Vec<f32>,
    /// Predictors of the first bands in this and the previous frame.
    predictors: [[[[f32; 8]; 2]; 3]; 2],
    /// Position between left and right at the borders of four parts.
    image: [[u8; 5]; BANDS / 4],
    grids: Grids,
}
#[derive(Clone)]
struct Grids {
    /// Bands with samples in the stream, or a third grid.
    present: u32,
    fine: u32,
    first: [[u8; 8]; 12],
    second: [[u8; 64]; 3],
    average: [i8; BANDS],
    third: [[i8; 8]; BANDS],
}
impl Default for Grids {
    fn default() -> Self {
        Self {
            present: 0,
            fine: 0,
            first: [[0; 8]; 12],
            second: [[0; 64]; 3],
            average: [0; BANDS],
            third: [[0; 8]; BANDS],
        }
    }
}
impl Channel {
    fn new() -> Self {
        Self {
            times: vec![[0.; PAST + TIMES]; BANDS],
            overlap: vec![0.; 128],
            predictors: Default::default(),
            image: [[16; 5]; BANDS / 4],
            grids: Grids::default(),
        }
    }
}
/// What two channels share.
#[derive(Clone, Default)]
struct Pair {
    quantizers: [u8; BANDS],
    /// One bit per 16 samples: opposite or middle and side, exchanged.
    opposite: [u8; BANDS],
    exchanged: [u8; BANDS],
    placed: bool,
}
pub struct Express {
    setup: Setup,
    channels: Vec<Channel>,
    pairs: [Pair; CHANNELS / 2],
    /// Order of the bands in the stream.
    order: [u8; BANDS],
    frame: usize,
    random: i32,
    tones: Vec<Tone>,
    head: usize,
    /// First and last tone by group and position in time.
    bounds: [[(u16, u16); 32]; 5],
    tone_scales: [u8; 6],
    low: [f32; 64],
    past: [[f32; 2]; 5],
    /// Cosines of the filter bank.
    kernel: Vec<f32>,
}
impl Default for Express {
    fn default() -> Self {
        Self {
            setup: Setup::default(),
            channels: vec![],
            pairs: Default::default(),
            order: [0; BANDS],
            frame: 0,
            random: 1,
            tones: vec![Tone::default(); TONES],
            head: 0,
            bounds: [[(0, 0); 32]; 5],
            tone_scales: [0; 6],
            low: [0.; 64],
            past: [[0.; 2]; 5],
            kernel: vec![],
        }
    }
}
mod grid;
mod payload;
mod synthesis;

/// Two channels and the place of what they share. The last one may be alone.
#[derive(Clone, Copy)]
struct Both {
    pair: usize,
    a: usize,
    b: usize,
}
impl Both {
    fn new(pair: usize, channels: usize) -> Self {
        let a = 2 * pair;
        Self {
            pair,
            a,
            b: (a + 1).min(channels - 1),
        }
    }
}

/// Number and content of the next chunk. The last may be cut short.
fn chunk<'a>(b: &mut &'a [u8]) -> Option<(usize, &'a [u8])> {
    let id = *b.first()? as usize;
    let (n, head) = if id & 0x80 != 0 {
        (u16::from_be_bytes([*b.get(1)?, *b.get(2)?]) as usize, 3)
    } else {
        (*b.get(1)? as usize, 2)
    };
    let (data, rest) = b[head..].split_at(n.min(b.len() - head));
    *b = rest;
    Some((id & 0x7f, data))
}
/// The part of a grid that a band belongs to.
fn part_of(starts: &[usize], band: usize) -> usize {
    starts.partition_point(|&v| v <= band).max(1) - 1
}
/// Eight scales with straight lines between some of them.
fn scales(b: &mut Low, out: &mut [u8; 8]) -> Option<()> {
    // Those that are missing remain zero.
    if b.short(20) {
        return Some(());
    }
    let mut last = b.code(FIRST_SCALE);
    let mut at = 0;
    while at < 7 {
        out[at] = last as u8;
        if b.short(20) {
            return Some(());
        }
        let n = b.code(DISTANCE) as usize + 1;
        if n > 7 - at {
            return None;
        }
        if b.short(20) {
            return Some(());
        }
        let next = last + scale_change(b.code(SCALE));
        for i in 1..n {
            // Rounds toward the last value.
            out[at + i] = (last + (next - last) * i as i32 / n as i32) as u8
        }
        last = next;
        at += n
    }
    out[7] = last as u8;
    Some(())
}
fn scale_change(code: i32) -> i32 {
    if code & 1 > 0 {
        (code + 1) >> 1
    } else {
        -(code >> 1)
    }
}
/// Direct coefficients from eight reflections.
fn predictor(b: &mut Low) -> [f32; 8] {
    let mut v = [0.; 8];
    for i in 0..8 {
        let r = TABLES.predictors[b.get(4)];
        let old = v;
        for k in 0..i {
            v[k] = old[k] + r * old[i - 1 - k]
        }
        v[i] = r
    }
    v
}
/// Divides each band in four at a position in time.
fn divide(times: &[[f32; PAST + TIMES]], at: usize, out: &mut [f32]) {
    let ([w0, w1, w2, w3], [c1, c2, c3, c4]) = (WINDOW, TURNS);
    for (x, out) in times.iter().zip(out.as_chunks_mut::<4>().0.iter_mut()) {
        let x = &x[at + PAST - 4..at + PAST + 4];
        let a = x[0] * w0 - x[3] * w3;
        let b = x[1] * w1 - x[2] * w2;
        let c = x[6] * w1 + x[5] * w2;
        let d = x[7] * w0 + x[4] * w3;
        out[0] = c1 * b - c2 * c + c4 * a - c3 * d;
        out[1] = c1 * d - c2 * a - c4 * b - c3 * c;
        out[2] = c3 * b + c2 * d - c4 * c + c1 * a;
        out[3] = c3 * a - c2 * b + c4 * d - c1 * c
    }
    // High bands leak into each other.
    for i in 12..times.len().saturating_sub(1) {
        for (k, w) in ALIAS.into_iter().enumerate() {
            let (a, b) = (out[4 * i + 3 - k] * w, out[4 * i + 4 + k] * w);
            out[4 * i + 3 - k] += b - a;
            out[4 * i + 4 + k] -= b + a
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmix_changes_layout_after_determining_bandwidth_and_noise() {
        let plain = [12, 7, 0, 0, 8, 0x16, 0, 0, 200, 0, 200];
        let mut mixed = plain;
        mixed[5] |= 0x20;
        let source = Setup::read(&mut Bits::new(&plain)).unwrap();
        let down = Setup::read(&mut Bits::new(&mixed)).unwrap();
        assert_eq!((source.total, source.channels, source.low), (5, 5, true));
        assert_eq!((down.total, down.channels, down.low), (7, 2, false));
        assert_eq!((source.noise, source.bands), (down.noise, down.bands));
        mixed[1] = 2;
        assert!(Setup::read(&mut Bits::new(&mixed)).is_none());
    }
}
