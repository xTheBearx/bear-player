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
    /// Both grids of a pair of channels and its samples in two parts.
    fn residual(&mut self, pair: usize, parts: [&[u8]; 4]) -> Option<()> {
        let s = self.setup;
        let a = 2 * pair;
        let p = Both {
            pair,
            a,
            b: (a + 1).min(s.channels - 1),
        };
        let [first, high, one, two] = parts;
        if !first.is_empty() {
            self.first_grid(&mut Low::new(first), p)?
        }
        if !high.is_empty() {
            self.high_grid(&mut Low::new(high), p)?
        }
        if first.is_empty() || high.is_empty() || one.is_empty() {
            return Some(());
        }
        let b = &mut Low::new(one);
        self.predictors(b, p, 2..3);
        self.samples(b, p, 2..4, false)?;
        self.second_grid(b, p, 0..1, false);
        self.samples(b, p, 4..6, false)?;
        if two.is_empty() {
            return Some(());
        }
        let b = &mut Low::new(two);
        self.second_grid(b, p, 1..3, false);
        self.samples(b, p, 6..s.pair, false)?;
        if p.a != p.b {
            self.other_grid(b, p)?;
            self.second_grid(b, p, 0..3, true)
        }
        self.samples(b, p, s.mono..s.bands, true)
    }
    fn first_grid(&mut self, b: &mut Low, p: Both) -> Option<()> {
        let s = self.setup;
        for i in 2..=part_of(&STARTS, s.bands - 1) {
            scales(b, &mut self.channels[p.a].grids.first[i])?;
            if p.a != p.b && FIRST[i] < s.mono {
                scales(b, &mut self.channels[p.b].grids.first[i])?
            }
        }
        if b.left() < 1 {
            return Some(());
        }
        for i in 4..s.bands {
            let v = (b.code(AVERAGE) - 16) as i8;
            self.channels[p.a].grids.average[i] = v;
            if p.a != p.b {
                let v = if i < s.mono {
                    (b.code(AVERAGE) - 16) as i8
                } else {
                    v
                };
                self.channels[p.b].grids.average[i] = v
            }
        }
        if b.left() < 0 {
            return None;
        }
        if p.a != p.b {
            if b.short(8) {
                return Some(());
            }
            let least = [b.get(4), b.get(4)];
            for i in 0..(s.bands - s.mono).div_ceil(4) {
                for (c, least) in [p.a, p.b].into_iter().zip(least) {
                    for v in &mut self.channels[c].image[i][1..] {
                        let code = b.code(IMAGE) as usize + least;
                        let at = 16 + (code >> 1) as isize * if code & 1 > 0 { 1 } else { -1 };
                        *v = if (0..34).contains(&at) { at as u8 } else { 16 }
                    }
                }
            }
            self.pairs[p.pair].placed = b.left() >= 0
        }
        Some(())
    }
    /// Values of the second channel where the first grid had only one.
    fn other_grid(&mut self, b: &mut Low, p: Both) -> Option<()> {
        let s = self.setup;
        let g = &mut self.channels[p.b].grids;
        for i in 2..=part_of(&STARTS, s.bands - 1) {
            if FIRST[i] >= s.mono {
                scales(b, &mut g.first[i])?
            }
        }
        for i in s.mono.max(4)..s.bands {
            if b.short(20) {
                break;
            }
            g.average[i] = (b.code(AVERAGE) - 16) as i8
        }
        Some(())
    }
    /// Quantizers and all about the first two bands.
    fn high_grid(&mut self, b: &mut Low, p: Both) -> Option<()> {
        let s = self.setup;
        let profile = b.get(8);
        let steep = profile >> 6;
        let level = profile >> 3 & 7;
        let mut quantizers = [0; BANDS];
        for (i, q) in quantizers[..s.bands].iter_mut().enumerate() {
            let rate = s.rate as usize >> (s.range - s.limited);
            let f = i * rate / s.bands;
            *q = match 18000 / (12 * f / 1000 + 100 + 40 * steep) + 20 * level {
                0..=95 => 1,
                96..=140 => 2,
                141..=180 => 3,
                181..=230 => 4,
                _ => 5,
            }
        }
        let order = ORDER[profile & 7].iter().copied().chain(8..BANDS);
        self.pairs[p.pair].quantizers = quantizers;
        for (q, from) in self.pairs[p.pair].quantizers.iter_mut().zip(order) {
            *q = quantizers[from]
        }
        self.predictors(b, p, 0..2);
        self.samples(b, p, 0..2, false)?;
        for i in 0..2 {
            for c in p.a..=p.b {
                scales(b, &mut self.channels[c].grids.first[i])?
            }
        }
        Some(())
    }
    /// The second grid has a scale for every other sample.
    fn second_grid(&mut self, b: &mut Low, p: Both, parts: std::ops::Range<usize>, other: bool) {
        let s = self.setup;
        for i in parts.start..parts.end.min(part_of(&SECOND, s.bands - 1) + 1) {
            for c in p.a..=p.b {
                if (c != p.a && SECOND[i] >= s.mono) != other {
                    if !other {
                        self.channels[c].grids.second[i] = self.channels[p.a].grids.second[i]
                    }
                    continue;
                }
                let v = &mut self.channels[c].grids.second[i];
                v.fill(0);
                for v in v.as_chunks_mut::<8>().0 {
                    if b.left() < 1 {
                        break;
                    }
                    if b.flag() {
                        for v in v {
                            if b.short(20) {
                                break;
                            }
                            *v = b.code(FINE) as u8
                        }
                    }
                }
            }
        }
    }
    fn third_grid(&mut self, b: &mut Low, p: Both, band: usize, other: bool) {
        for c in p.a..=p.b {
            let g = &mut self.channels[c].grids;
            if (c != p.a && band >= self.setup.mono) != other || g.fine >> band & 1 > 0 {
                continue;
            }
            for v in &mut g.third[band] {
                if b.short(20) {
                    return;
                }
                *v = (b.code(COARSE) - 16) as i8
            }
            g.fine |= 1 << band
        }
    }
    fn predictors(&mut self, b: &mut Low, p: Both, bands: std::ops::Range<usize>) {
        for band in bands {
            let sets = if band < 2 { 2 } else { 1 };
            for c in p.a..=p.b {
                if b.short(32 * sets as isize) {
                    return;
                }
                for set in &mut self.channels[c].predictors[self.frame & 1][band][..sets] {
                    *set = predictor(b)
                }
            }
        }
    }
    /// Samples of some bands. `other`: those of the second channel that the
    /// first pass left out.
    fn samples(
        &mut self,
        b: &mut Low,
        p: Both,
        bands: std::ops::Range<usize>,
        other: bool,
    ) -> Option<()> {
        let s = self.setup;
        for i in bands {
            let band = if i < 6 {
                i
            } else if other && i < s.pair {
                self.order[i] as usize
            } else {
                if b.short(28) {
                    break;
                }
                let v = b.get(s.limited + 3).max(6);
                self.order[i] = v as u8;
                v
            };
            if band >= s.bands {
                return None;
            }
            if i == 12 {
                for v in 4..s.plain {
                    self.third_grid(b, p, v, other)
                }
            } else if i < 12 && band >= 4 {
                self.third_grid(b, p, band, other)
            }
            let pair = &mut self.pairs[p.pair];
            if p.a != p.b {
                if b.short(20) {
                    break;
                }
                if !other || band >= s.pair {
                    pair.opposite[band] = b.get(8) as u8
                }
                if other && band >= s.mono {
                    pair.exchanged[band] = b.get(8) as u8
                }
            }
            let quantizer = pair.quantizers[i];
            if quantizer == 0 {
                return None;
            }
            if i < s.pair && band >= s.mono {
                if !other {
                    self.band(b, p.a, band, quantizer, false)
                } else if p.a != p.b {
                    self.band(b, p.b, band, quantizer, true)
                }
            } else {
                self.band(b, p.a, band, quantizer, false);
                if p.a != p.b {
                    self.band(b, p.b, band, quantizer, false)
                }
            }
        }
        Some(())
    }
    fn random(&mut self, scale: f32) -> f32 {
        self.random = self.random.wrapping_mul(1103515245).wrapping_add(12345);
        self.random as f32 * scale
    }
    /// The samples of one band, with noise in place of missing ones.
    fn band(&mut self, b: &mut Low, channel: usize, band: usize, quantizer: u8, whole: bool) {
        if b.short(20) {
            return;
        }
        let second = b.flag();
        let out = &mut self.channels[channel].times[band][PAST..];
        let mut n = 0;
        let mut put = |v: f32| {
            if let Some(o) = out.get_mut(n) {
                *o = v;
                n += 1
            }
        };
        let left = b.left().max(0) as usize;
        match quantizer {
            1 => {
                for _ in 0..(left / 8).min(TIMES / 8) {
                    let code = b.get(8);
                    (0..8).for_each(|k| put([-0.47, 0.47][code >> k & 1]))
                }
            }
            2 if second => {
                for _ in 0..TIMES {
                    if b.left() < 2 {
                        break;
                    }
                    put(if b.flag() {
                        [-0.645, 0.645][b.get(1)]
                    } else {
                        0.
                    })
                }
            }
            2 => {
                for _ in 0..(left / 8).min(TIMES.div_ceil(5)) {
                    // Digits with the most significant first. Others are zero.
                    let code = Some(b.get(8)).filter(|&v| v < 243).unwrap_or(121);
                    for d in [81, 27, 9, 3, 1] {
                        put([-0.645, 0., 0.645][code / d % 3])
                    }
                }
            }
            3 => {
                for _ in 0..(left / 7).min(TIMES.div_ceil(3)) {
                    let code = Some(b.get(7)).filter(|&v| v < 125).unwrap_or(62);
                    for d in [25, 5, 1] {
                        put([-0.875, -0.375, 0., 0.375, 0.875][code / d % 5])
                    }
                }
            }
            4 => {
                for _ in 0..TIMES {
                    if b.left() < 6 {
                        break;
                    }
                    put(LEVELS[b.code(LEVEL) as usize & 7])
                }
            }
            _ => {
                for _ in 0..(left / 4).min(TIMES) {
                    put(b.get(4) as f32 * 0.175 - 1.3125)
                }
            }
        }
        if whole && b.left() < 20 {
            return;
        }
        let scale = self.setup.noise(band);
        for i in n..TIMES {
            self.channels[channel].times[band][PAST + i] = self.random(scale)
        }
        self.channels[channel].grids.present |= 1 << band
    }
    /// Bands without samples get noise with the envelope of lower ones.
    fn fill(&mut self, channel: usize) {
        for band in 0..self.setup.bands {
            if self.channels[channel].grids.present >> band & 1 > 0 {
                continue;
            }
            let scale = self.setup.noise(band);
            for i in 0..TIMES {
                let v = if band < 2 { 0. } else { self.random(scale) };
                let times = &mut self.channels[channel].times;
                let level = if band < 10 {
                    1.
                } else {
                    let sum: f32 = times[2..6].iter().map(|t| t[PAST + i].abs()).sum();
                    sum * 0.25 + 0.5
                };
                times[band][PAST + i] = v * level
            }
        }
    }
    /// Applies the scales of the three grids.
    fn scale(&mut self, channel: usize) {
        let t = &*TABLES;
        let c = &mut self.channels[channel];
        for band in 0..self.setup.bands {
            let i = part_of(&STARTS, band);
            let (g, w) = (&c.grids.first, &t.weights);
            let base: [i32; 8] = std::array::from_fn(|k| {
                (w[i][band] * g[i][k] as i32 + w[i + 1][band] * g[i + 1][k] as i32) >> 7
            });
            let out = &mut c.times[band][PAST..];
            if band < 4 {
                for (out, v) in out.as_chunks_mut::<16>().0.iter_mut().zip(base) {
                    let level = t.levels[(v as u8 as usize).min(LOUD)];
                    out.iter_mut().for_each(|v| *v *= level)
                }
                continue;
            }
            let second = &c.grids.second[part_of(&SECOND, band)];
            for (k, out) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let v =
                    base[k / 8] - c.grids.average[band] as i32 - c.grids.third[band][k / 8] as i32;
                // Values below zero wrap around to the loudest level.
                let v = v as u8 as i32 - second[k] as i32;
                let level = t.levels[(v as u32 as usize).min(LOUD)];
                out.iter_mut().for_each(|v| *v *= level)
            }
        }
    }
    /// Left and right from middle and side or from one channel.
    fn join(&mut self, p: Both) {
        let s = self.setup;
        let (a, b) = self.channels.split_at_mut(p.b);
        let (a, b) = (&mut a[p.a], &mut b[0]);
        let pair = &self.pairs[p.pair];
        for band in 0..s.bands {
            let present = b.grids.present >> band & 1 > 0;
            for part in 0..TIMES / 16 {
                let opposite = pair.opposite[band] >> part & 1 > 0;
                let exchanged = pair.exchanged[band] >> part & 1 > 0;
                let range = PAST + 16 * part..PAST + 16 * part + 16;
                let (a, b) = (&mut a.times[band][range.clone()], &mut b.times[band][range]);
                for (a, b) in a.iter_mut().zip(b) {
                    let (x, y) = (*a, *b);
                    if band < s.mono {
                        if opposite && present {
                            (*a, *b) = ((x + y) * 0.5, (x - y) * 0.5)
                        }
                    } else if !present {
                        *b = if opposite && pair.placed { -x } else { x }
                    } else if exchanged {
                        (*a, *b) = (y, if opposite { -x } else { x })
                    }
                }
            }
        }
    }
    /// Undoes the prediction in the lowest bands.
    fn predict(&mut self, channel: usize) {
        let now = self.frame & 1;
        let c = &mut self.channels[channel];
        for band in 0..3 {
            if c.grids.present >> band & 1 == 0 {
                continue;
            }
            // Each set begins 16 samples late.
            let sets = |f: usize, i: usize| c.predictors[f][band][i];
            let parts = if band < 2 {
                [
                    (16, sets(now ^ 1, 1)),
                    (64, sets(now, 0)),
                    (48, sets(now, 1)),
                ]
            } else {
                [(16, sets(now ^ 1, 0)), (112, sets(now, 0)), (0, [0.; 8])]
            };
            let mut at = PAST;
            for (n, set) in parts {
                for _ in 0..n {
                    let sum: f32 = (0..8).map(|k| set[k] * c.times[band][at - 1 - k]).sum();
                    c.times[band][at] -= sum;
                    at += 1
                }
            }
        }
    }
    /// Places what both channels share between left and right.
    fn place(&mut self, p: Both) {
        let s = self.setup;
        let present = self.channels[p.b].grids.present;
        for c in p.a..=p.b {
            let c = &mut self.channels[c];
            for band in (s.mono..s.bands).filter(|&i| present >> i & 1 == 0) {
                let image = c.image[(band - s.mono) / 4].map(|v| TABLES.images[v as usize]);
                for (i, v) in c.times[band][PAST..].iter_mut().enumerate() {
                    let (k, i) = (i / 32, (i % 32) as f32);
                    *v *= (32. - i) * image[k] + i * image[k + 1]
                }
            }
        }
    }
    fn filter(&mut self) -> Sound {
        let s = self.setup;
        let mut list = vec![];
        for pair in 0..s.channels.div_ceil(2) {
            let a = 2 * pair;
            let p = Both {
                pair,
                a,
                b: (a + 1).min(s.channels - 1),
            };
            for c in p.a..=p.b {
                self.fill(c)
            }
            for c in p.a..=p.b {
                self.scale(c)
            }
            if p.a != p.b {
                self.join(p)
            }
            for c in p.a..=p.b {
                self.predict(c)
            }
            if p.a != p.b && self.pairs[pair].placed {
                self.place(p)
            }
        }
        // Pairs come before the centre.
        let speakers = [(2, 1), (2, 2), (4, 3), (4, 4), (1, 0)];
        let speakers = speakers.iter().filter(|v| s.mask & v.0 != 0);
        for (c, &(_, speaker)) in speakers.enumerate().take(s.channels) {
            list.push((speaker, self.synthesize(c)))
        }
        if s.low {
            list.push((5, self.interpolate()))
        }
        Sound {
            rate: s.rate,
            channels: list,
        }
    }
    /// Bands and tones to samples of 24 bits.
    fn synthesize(&mut self, channel: usize) -> Vec<i32> {
        let s = self.setup;
        let n = 32 << s.range;
        let mut out = Vec::with_capacity(32 * n);
        let mut lines = [0.; 4 * BANDS];
        let mut turned = [0.; 128];
        for part in 0..TIMES / 4 {
            divide(
                &self.channels[channel].times[..s.bands],
                4 * part,
                &mut lines,
            );
            self.add_tones(channel, part, &mut lines);
            turned[..n].fill(0.);
            for (x, row) in lines[..4 * s.bands].iter().zip(self.kernel.chunks_exact(n)) {
                for (t, k) in turned[..n].iter_mut().zip(row) {
                    *t += x * k
                }
            }
            let overlap = &mut self.channels[channel].overlap;
            let w = |i: usize| TABLES.window[i << (2 - s.range)];
            for i in 0..n {
                let (up, down) = if i < n / 2 {
                    (turned[n / 2 + i], -turned[n / 2 - 1 - i])
                } else {
                    (-turned[3 * n / 2 - 1 - i], -turned[i - n / 2])
                };
                let v = up * w(i) + overlap[i];
                overlap[i] = down * w(n - 1 - i);
                out.push((v * (1 << 23) as f32).round() as i32)
            }
        }
        for t in &mut self.channels[channel].times[..s.bands] {
            t.copy_within(TIMES.., 0)
        }
        out
    }
    /// Tones rise in one part of time and fall in the next.
    fn add_tones(&mut self, channel: usize, part: usize, lines: &mut [f32]) {
        // The residual is late by 22 parts.
        let part = part as isize - 22;
        for group in 0..5 {
            let at = ((self.frame << group) as isize + (part >> (5 - group))) as usize;
            let step = ((part & 31) as usize) << group & 31;
            let step = step + (1 << group) - 1;
            if let Some(fall) = 30usize.checked_sub(step) {
                self.add_group(channel, group, at.wrapping_sub(1) & 31, fall, lines)
            }
            self.add_group(channel, group, at & 31, step, lines)
        }
    }
    fn add_group(&mut self, c: usize, group: usize, at: usize, step: usize, lines: &mut [f32]) {
        let t = &*TABLES;
        let (from, to) = self.bounds[group][at];
        let count = (to as usize).wrapping_sub(from as usize) % TONES;
        for i in 0..count {
            let tone = &mut self.tones[(from as usize + i) % TONES];
            let phase = tone.phase[c];
            tone.phase[c] = phase.wrapping_add(tone.turn);
            if tone.level[c] == 0 {
                continue;
            }
            let level = t.envelope[step] * t.levels[tone.level[c] as usize];
            let x = level * t.cosines[phase as usize];
            let y = level * t.cosines[phase.wrapping_add(64) as usize];
            let line = tone.line as isize;
            for (k, w) in t.shapes[tone.offset as usize].iter().enumerate() {
                let at = line + k as isize - 5;
                // Lines below zero fold back, except those of the first.
                let at = if at < 0 { -1 - at } else { at };
                if line == 0 && k < 5 {
                    continue;
                }
                lines[at as usize] += w * [-y, x, y, -x][k % 4]
            }
        }
    }
    fn interpolate(&mut self) -> Vec<i32> {
        let n = 16 << self.setup.range;
        let mut out = Vec::with_capacity(64 * n);
        for v in self.low {
            for i in 0..n {
                let mut v = if i == 0 { v } else { 0. };
                for (p, k) in self.past.iter_mut().zip(&LOW) {
                    let next = p[0] * k[0] + p[1] * k[1] + v;
                    v = p[0] * k[2] + p[1] * k[3] + next;
                    *p = [p[1], next]
                }
                out.push((v * (1 << 23) as f32).round() as i32)
            }
        }
        out
    }
}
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
