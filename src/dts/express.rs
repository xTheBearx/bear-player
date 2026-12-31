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
        let mut mask = low(b)?;
        let version = low(b)?;
        let flags = b.get(8)?;
        if rate > 48000 || mask & 7 == 0 || version >> 8 != 8 || flags & 0x40 != 0 {
            return None;
        }
        let high = b.get(8)?;
        let original = low(b)? | (high & 15) << 16;
        let scaled = low(b)? | (high >> 4) << 16;
        let pairs = mask & 0xae66;
        let mut total = (mask & !8).count_ones() as usize + pairs.count_ones() as usize;
        let mut channels = total.min(CHANNELS);
        let limit = match flags & 0x1c {
            0x14 => 0,
            0x08 => 1,
            0x10 => 2,
            _ => return None,
        };
        let range = [0, 1, 2, 3, 4, 1, 2, 3, 4, 4, 0, 1, 2, 3, 4, 4][code];
        let limited = usize::checked_sub(range, limit)?;
        let half = (rate as usize >> limit) / 2;
        let bands = 8 << limited;
        let plain = match original / (total + 2) {
            44000.. => 24000,
            25000.. => 18000,
            _ => 16000,
        };
        let part = |rate: usize| (bands * rate / half).min(bands);
        // The filters of the low frequency channel are made for 48 kHz.
        let mut low = flags & 2 != 0 && rate == 48000;
        // The loudness follows the rate before a downmix is added.
        let share = scaled / total;
        if flags & 0x20 != 0 {
            // A downmix comes before all other channels.
            if !(3..=TOTAL - 2).contains(&total) {
                return None;
            }
            total += 2;
            channels = 2;
            mask = 2;
            low = false
        }
        Some(Self {
            rate,
            mask,
            low,
            channels,
            total,
            range,
            limited,
            bands,
            plain: part(plain),
            mono: part(2000),
            pair: part(14000),
            noise: 0.85 + (share.clamp(14000, 32000) - 14000) as f32 / 120000.,
        })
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
impl Express {
    fn setup(&mut self, s: Setup) {
        let old = std::mem::replace(&mut self.setup, s);
        if (old.rate, old.bands, old.channels) == (s.rate, s.bands, s.channels) {
            return;
        }
        *self = Self {
            setup: s,
            random: self.random,
            ..Self::default()
        };
        self.channels = (0..s.channels).map(|_| Channel::new()).collect();
        let n = 32 << s.range;
        let scale = (4f64 / (1 << s.limited) as f64).sqrt() / (1 << 17) as f64;
        self.kernel = (0..n * n)
            .map(|i| {
                let (k, i) = (i / n, i % n);
                let turn = (2 * k + 1) * (2 * i + 1) % (8 * n);
                (scale * (PI * turn as f64 / (4 * n) as f64).cos()) as f32
            })
            .collect()
    }
    /// The sound of one frame.
    pub fn read(&mut self, data: &[u8]) -> Option<Sound> {
        let mut b = Bits::new(data);
        if b.get(32)? != SYNC {
            return None;
        }
        match b.get(8)? {
            1 if self.setup.rate > 0 => (),
            2 => match Setup::read(&mut b) {
                Some(s) => self.setup(s),
                None => {
                    self.setup.rate = 0;
                    return None;
                }
            },
            _ => return None,
        }
        let (id, body) = chunk(&mut data.get(b.pos / 8..)?)?;
        let mut rest = match id {
            // The other kind has no checksum.
            4 => body.get(2..)?,
            6 => body,
            _ => return None,
        };
        self.begin();
        let mut parts: [&[u8]; 128] = [&[]; 128];
        while let Some((id, data)) = chunk(&mut rest) {
            parts[id] = data
        }
        // Damage in one part leaves the others intact.
        let _ = self.low(parts[0x0a]);
        for id in [0x0e, 0x10, 0x16] {
            let _ = self.tonal(parts[id], id);
        }
        for group in 0..5 {
            for first in [0x11, 0x17] {
                let data = parts[first + 4 - group];
                if !data.is_empty() {
                    let _ = self.tones(&mut Low::new(data), group);
                }
            }
        }
        for pair in 0..self.setup.channels.div_ceil(2) {
            let _ = self.residual(pair, [0x30, 0x40, 0x50, 0x60].map(|id| parts[id + pair]));
        }
        Some(self.filter())
    }
    /// Clears what belongs to a single frame.
    fn begin(&mut self) {
        self.pairs = Default::default();
        self.order = [0xff; BANDS];
        self.tone_scales = [0; 6];
        self.low = [0.; 64];
        self.frame = (self.frame + 1) & 31;
        for c in &mut self.channels {
            c.grids = Grids::default();
            for v in &mut c.image {
                (v[0], v[4]) = (v[4], 16)
            }
            c.predictors[self.frame & 1] = Default::default()
        }
        let head = self.head as u16;
        for group in 0..5 {
            for i in 0..1 << group {
                self.bounds[group][((self.frame << group) + i) & 31] = (head, head)
            }
        }
    }
    /// Steps of the low frequency channel with four or six bits.
    fn low(&mut self, data: &[u8]) -> Option<()> {
        if !self.setup.low || data.is_empty() {
            return Some(());
        }
        let wide = data.len() >= 52;
        if data.len() < 35 {
            return None;
        }
        let steps = &TABLES.steps[!wide as usize];
        let mut b = Low::new(data);
        let (bits, first) = if wide { (5, 24) } else { (3, 16) };
        let start = (b.get(first) as i32) << (32 - first) >> (32 - first);
        let mut value = start as f32 / ((1 << (first - 1)) - 1) as f32;
        let mut at = b.get(8) as i32;
        let mut step = *steps.get(at as usize)?;
        let scale = (16 << self.setup.range) as f32 * 7.826_589_4e-6;
        for v in &mut self.low {
            let code = b.get(bits + 1);
            let size = code & ((1 << bits) - 1);
            let delta = step * (2 * size + 1) as f32 / (1 << bits) as f32;
            let sign = if code >> bits > 0 { -delta } else { delta };
            value = (value + sign).clamp(-3., 3.);
            let size = size as i32;
            at += match (wide, size) {
                (true, ..16) => -8 + size / 2,
                (true, _) => size / 2 - 7,
                (false, ..4) => size - 4,
                (false, _) => 2 * size - 6,
            };
            at = at.clamp(0, steps.len() as i32 - 1);
            step = steps[at as usize];
            *v = value * scale
        }
        Some(())
    }
    /// Scales of the tones, all groups of them or both.
    fn tonal(&mut self, data: &[u8], id: usize) -> Option<()> {
        if data.is_empty() {
            return Some(());
        }
        let mut b = Low::new(data);
        if id != 0x10 {
            if b.left() < 36 {
                return None;
            }
            for v in &mut self.tone_scales {
                *v = b.get(6) as u8
            }
        }
        if id != 0x0e {
            for group in 0..5 {
                self.tones(&mut b, group)?
            }
        }
        Some(())
    }
    /// The tones of a group. Higher groups have shorter ones.
    fn tones(&mut self, b: &mut Low, group: usize) -> Option<()> {
        let s = self.setup;
        let bits = s.total.next_power_of_two().ilog2() as usize;
        let mut part = 0;
        while part < 1 << group {
            let at = ((self.frame << group) + part) & 31;
            self.bounds[group][at] = (self.head as u16, self.head as u16);
            let mut place = 1;
            loop {
                if b.left() < 1 {
                    return None;
                }
                let code = b.code(GROUPS + group) as usize;
                let jump = *JUMPS.get(code)? as usize + b.get(code >> 2);
                if jump <= 1 {
                    // One of the two ends skips eight parts.
                    part += if jump == 1 { 8 } else { 1 };
                    break;
                }
                place += jump - 2;
                if place >> (5 - group) > s.bands * 4 - 6 {
                    return None;
                }
                self.tone(b, place, group, bits);
                self.bounds[group][at].1 = self.head as u16;
                place += 1
            }
        }
        Some(())
    }
    fn tone(&mut self, b: &mut Low, place: usize, group: usize, bits: usize) {
        let s = self.setup;
        let main = b.get(bits);
        let band = match place >> (7 - group) {
            v @ ..4 => [0, 1, 2, 2][v],
            v => (v.ilog2() + 1).min(5) as usize,
        };
        let level = b.code(TONE_SCALE) + self.tone_scales[band] as i32 + s.limited as i32 - 2;
        let level = if (0..LOUD as i32).contains(&level) {
            level
        } else {
            0
        };
        let phase = b.get(3) as i32;
        let mut channels = [(0, 0); TOTAL];
        channels[main] = (level, phase);
        for (i, c) in channels[..s.total].iter_mut().enumerate() {
            if i != main && b.flag() {
                *c = (level - b.code(TONE_LEVEL), phase - b.code(TONE_PHASE))
            }
        }
        if level == 0 {
            return;
        }
        let line = place >> (5 - group);
        let offset = (place & ((1 << (5 - group)) - 1)) << group;
        let turn = 0u8
            .wrapping_sub((line as u8 & 1) << 7)
            .wrapping_sub(4 * offset as u8);
        let shift = PHASES[(line & 3) * 2 + (place & 1)]
            .wrapping_sub(((turn as usize) << (5 - group)) as u8)
            .wrapping_add(turn);
        // The first turn counts as a whole one.
        let mut tone = Tone {
            line: line as u8,
            offset: offset as u8,
            turn,
            ..Tone::default()
        };
        for (i, &(level, phase)) in channels[..s.channels].iter().enumerate() {
            tone.level[i] = if (0..LOUD as i32).contains(&level) {
                level as u8
            } else {
                0
            };
            tone.phase[i] = (128 - phase * 32) as u8;
            tone.phase[i] = tone.phase[i].wrapping_add(shift)
        }
        self.tones[self.head] = tone;
        self.head = (self.head + 1) % TONES
    }
}
mod grid;
mod synthesis;

/// Two channels and the place of what they share. The last one may be alone.
#[derive(Clone, Copy)]
struct Both {
    pair: usize,
    a: usize,
    b: usize,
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
        let code = b.code(SCALE);
        let next = last
            + if code & 1 > 0 {
                (code + 1) >> 1
            } else {
                -(code >> 1)
            };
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
