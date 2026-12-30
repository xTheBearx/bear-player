// ETSI TS 102 366, sections 4-7. All allocation arithmetic uses the
// integer logarithmic domain. Tables 6.14-16 are indexed in bitstream order.
mod hybrid;
mod spectral;
mod vectors;
use crate::{
    Media, aac,
    bits::Bits,
    mix,
    surround::{Mixed, Pcm},
};
const H: [[i32; 50]; 3] = [
    [
        1232, 1232, 1088, 1024, 992, 960, 944, 944, 928, 928, 928, 928, 928, 912, 912, 912, 896,
        896, 880, 880, 864, 864, 848, 848, 832, 832, 816, 800, 784, 768, 752, 752, 752, 752, 768,
        784, 832, 912, 992, 1056, 1120, 1168, 1184, 1120, 1088, 1088, 1312, 2048, 2112, 2112,
    ],
    [
        1264, 1264, 1120, 1040, 992, 976, 960, 944, 944, 928, 928, 928, 928, 928, 912, 912, 912,
        896, 896, 896, 880, 880, 864, 864, 848, 848, 832, 832, 800, 784, 768, 752, 752, 752, 752,
        768, 800, 848, 912, 992, 1056, 1104, 1184, 1168, 1120, 1088, 1152, 1584, 2112, 2112,
    ],
    [
        1408, 1408, 1200, 1104, 1056, 1008, 992, 976, 960, 944, 944, 944, 928, 928, 928, 928, 928,
        928, 928, 928, 912, 912, 912, 912, 896, 896, 896, 880, 864, 848, 832, 816, 800, 784, 768,
        752, 752, 752, 768, 784, 816, 848, 960, 1040, 1136, 1184, 1120, 1088, 1104, 1248,
    ],
];
const ADD: [i32; 256] = [
    64, 63, 62, 61, 60, 59, 58, 57, 56, 55, 54, 53, 52, 52, 51, 50, 49, 48, 47, 47, 46, 45, 44, 44,
    43, 42, 41, 41, 40, 39, 38, 38, 37, 36, 36, 35, 35, 34, 33, 33, 32, 32, 31, 30, 30, 29, 29, 28,
    28, 27, 27, 26, 26, 25, 25, 24, 24, 23, 23, 22, 22, 21, 21, 21, 20, 20, 19, 19, 19, 18, 18, 18,
    17, 17, 17, 16, 16, 16, 15, 15, 15, 14, 14, 14, 13, 13, 13, 13, 12, 12, 12, 12, 11, 11, 11, 11,
    10, 10, 10, 10, 10, 9, 9, 9, 9, 9, 8, 8, 8, 8, 8, 8, 7, 7, 7, 7, 7, 7, 6, 6, 6, 6, 6, 6, 6, 6,
    5, 5, 5, 5, 5, 5, 5, 5, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3,
    3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0,
];
const BAP: [usize; 64] = [
    0, 1, 1, 1, 1, 1, 2, 2, 3, 3, 3, 4, 4, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8, 8, 9, 9, 9, 9,
    10, 10, 10, 10, 11, 11, 11, 11, 12, 12, 12, 12, 13, 13, 13, 13, 14, 14, 14, 14, 14, 14, 14, 14,
    15, 15, 15, 15, 15, 15, 15, 15, 15,
];
const EDGES: [usize; 51] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 31, 34, 37, 40, 43, 46, 49, 55, 61, 67, 73, 79, 85, 97, 109, 121, 133, 157, 181,
    205, 229, 253,
];
struct Channel {
    hybrid: Option<Vec<[f64; 6]>>,
    lo: usize,
    end: usize,
    exp: [i32; 256],
    bap: [usize; 256],
    coeff: [f64; 256],
    gain: i32,
    fine: i32,
    delta: [i32; 50],
    dither: bool,
    short: bool,
}
impl Default for Channel {
    fn default() -> Self {
        Self {
            hybrid: None,
            lo: 0,
            end: 0,
            exp: [0; 256],
            bap: [0; 256],
            coeff: [0.; 256],
            gain: 0,
            fine: 0,
            delta: [0; 50],
            dither: false,
            short: false,
        }
    }
}
#[derive(Default)]
struct Allocation {
    slow: i32,
    fast: i32,
    sgain: i32,
    knee: i32,
    floor: i32,
    snr: i32,
    fleak: i32,
    sleak: i32,
    rate: usize,
}
impl Allocation {
    fn info(&mut self, b: &mut Bits) -> Option<()> {
        self.slow = [15, 17, 19, 21][b.get(2)?];
        self.fast = [63, 83, 103, 123][b.get(2)?];
        self.sgain = [1344, 1240, 1144, 1040][b.get(2)?];
        self.knee = [0, 1792, 2304, 2816][b.get(2)?];
        self.floor = [752, 688, 624, 560, 496, 368, 240, -2048][b.get(3)?];
        Some(())
    }
    fn assign(&self, c: &mut Channel) -> Option<()> {
        if c.end > 253 || c.lo >= c.end || c.end < 7 {
            return None;
        }
        if self.snr == -960 && c.fine == 0 {
            c.bap.fill(0);
            return Some(());
        }
        let pointers = if c.hybrid.is_some() {
            &hybrid::POINTERS
        } else {
            &BAP
        };
        // Coupling may begin inside a band.
        let first = EDGES.partition_point(|&s| s <= c.lo) - 1;
        let stop = EDGES.partition_point(|&s| s < c.end);
        let mut power = [0i32; 51];
        let psd = |i: usize| 3072 - 128 * c.exp[i];
        for i in first..stop {
            let lo = EDGES[i].max(c.lo);
            let mut v = psd(lo);
            for j in lo + 1..EDGES[i + 1].min(c.end) {
                let z = psd(j);
                v = v.max(z) + ADD[((v - z).unsigned_abs() as usize / 2).min(255)];
            }
            power[i] = v;
        }
        let (mut fast, mut slow) = (self.fleak, self.sleak);
        let mut low = 0;
        let mut initial = first == 0;
        for i in first..stop {
            let p = power[i];
            if first == 0 && i < 20 && !(stop == 7 && i == 6) {
                if power[i + 1] == p + 256 {
                    low = if i < 7 { 384 } else { 320 }
                } else if p > power[i + 1] {
                    low = (low - 64).max(0)
                }
            } else if (20..22).contains(&i) {
                low = (low - 128).max(0)
            }
            let mut excite = if initial {
                fast = p - c.gain;
                slow = p - self.sgain;
                if i >= 2 && (p <= power[i + 1] || i == 6) {
                    initial = false
                }
                fast - low
            } else {
                fast = (fast - self.fast).max(p - c.gain);
                slow = (slow - self.slow).max(p - self.sgain);
                (fast - if i < 22 { low } else { 0 }).max(slow)
            };
            excite += (self.knee - p).max(0) >> 2;
            let mask = excite.max(H[self.rate][i]) + c.delta[i];
            let floor = ((mask - self.snr - c.fine - self.floor).max(0) & 0x1fe0) + self.floor;
            for j in EDGES[i].max(c.lo)..EDGES[i + 1].min(c.end) {
                c.bap[j] = pointers[((psd(j) - floor) >> 5).clamp(0, 63) as usize]
            }
        }
        Some(())
    }
}
impl Channel {
    fn exponents(&mut self, b: &mut Bits, strategy: usize) -> Option<()> {
        if strategy == 0 {
            return Some(());
        }
        let repeat = 1 << (strategy - 1);
        let mut v = b.get(4)? as i32;
        let mut i = self.lo;
        if i == 0 {
            self.exp[0] = v;
            i += 1
        } else {
            v *= 2
        }
        while i < self.end {
            let code = b.get(7)?;
            if code >= 125 {
                return None;
            }
            for div in [25, 5, 1] {
                v += (code / div % 5) as i32 - 2;
                if !(0..=24).contains(&v) {
                    return None;
                }
                for _ in 0..repeat {
                    if i < self.end {
                        *self.exp.get_mut(i)? = v
                    }
                    i += 1
                }
            }
        }
        Some(())
    }
}
#[derive(Default)]
struct Group {
    cache: [Vec<f64>; 3],
}
impl Group {
    fn value(&mut self, b: &mut Bits, k: usize) -> Option<f64> {
        match k {
            0 => Some(0.),
            1 | 2 | 4 => {
                let (n, size, width) = match k {
                    1 => (3, 3, 5),
                    2 => (5, 3, 7),
                    _ => (11, 2, 7),
                };
                let list = &mut self.cache[k / 2];
                if list.is_empty() {
                    let mut code = b.get(width)?;
                    for _ in 0..size {
                        let q = code % n;
                        code /= n;
                        list.push(((2 * q + 1) as f64 - n as f64) / n as f64)
                    }
                    if code != 0 {
                        return None;
                    }
                }
                list.pop()
            }
            3 | 5 => {
                let n = if k == 3 { 7 } else { 15 };
                let q = b.get(if k == 3 { 3 } else { 4 })?;
                Some(((2 * q + 1) as f64 - n as f64) / n as f64)
            }
            _ => {
                let width = [5, 6, 7, 8, 9, 10, 11, 12, 14, 16][k - 6];
                let sign = 1 << (width - 1);
                Some(((b.get(width)? as i32 ^ sign) - sign) as f64 / sign as f64)
            }
        }
    }
    fn unpack(&mut self, b: &mut Bits, c: &mut Channel, block: usize) -> Option<()> {
        if c.hybrid.is_some() {
            return hybrid::unpack(b, c, block);
        }
        c.coeff.fill(0.);
        for i in c.lo..c.end {
            c.coeff[i] = self.value(b, c.bap[i])? * 2f64.powi(-c.exp[i])
        }
        Some(())
    }
}
// Table E.1.9 specifies the six-block exponent patterns.
const STRATEGY: [[usize; 6]; 32] = [
    [1, 0, 0, 0, 0, 0],
    [1, 0, 0, 0, 0, 3],
    [1, 0, 0, 0, 2, 0],
    [1, 0, 0, 0, 3, 3],
    [2, 0, 0, 2, 0, 0],
    [2, 0, 0, 2, 0, 3],
    [2, 0, 0, 3, 2, 0],
    [2, 0, 0, 3, 3, 3],
    [2, 0, 1, 0, 0, 0],
    [2, 0, 2, 0, 0, 3],
    [2, 0, 2, 0, 2, 0],
    [2, 0, 2, 0, 3, 3],
    [2, 0, 3, 2, 0, 0],
    [2, 0, 3, 2, 0, 3],
    [2, 0, 3, 3, 2, 0],
    [2, 0, 3, 3, 3, 3],
    [3, 1, 0, 0, 0, 0],
    [3, 1, 0, 0, 0, 3],
    [3, 2, 0, 0, 2, 0],
    [3, 2, 0, 0, 3, 3],
    [3, 2, 0, 2, 0, 0],
    [3, 2, 0, 2, 0, 3],
    [3, 2, 0, 3, 2, 0],
    [3, 2, 0, 3, 3, 3],
    [3, 3, 1, 0, 0, 0],
    [3, 3, 2, 0, 0, 3],
    [3, 3, 2, 0, 2, 0],
    [3, 3, 2, 0, 3, 3],
    [3, 3, 3, 2, 0, 0],
    [3, 3, 3, 2, 0, 3],
    [3, 3, 3, 3, 2, 0],
    [3, 3, 3, 3, 3, 3],
];
#[derive(Default)]
struct Enhanced {
    spectral: spectral::Extension,
    active: bool,
    stream_type: usize,
    block: usize,
    change: [bool; 6],
    coupled: [bool; 6],
    exponents: [[usize; 7]; 6],
    coordinates: [bool; 5],
    enhanced_coupling: bool,
    ecpl_joined: [bool; 22],
    leak: bool,
    short: bool,
    dither: bool,
    allocation: bool,
    gains: bool,
    delta: bool,
    skip: bool,
    snr: usize,
}
struct Frame {
    range: [f64; 2],
    weights: [mix::Gains; 6],
    seed: u32,
    e: Enhanced,
    ch: Vec<Channel>,
    a: Allocation,
    n: usize,
    mode: usize,
    lfe: bool,
    join: [bool; 5],
    phase: bool,
    bands: Vec<usize>,
    coords: [[f64; 22]; 5],
    remat: [bool; 4],
}
impl Frame {
    fn new(mode: usize, lfe: bool, rate: usize) -> Self {
        let n = [2, 1, 2, 3, 3, 4, 4, 5][mode];
        let mut ch: Vec<_> = (0..n + 2).map(|_| Channel::default()).collect();
        ch[n + 1].end = 7;
        Self {
            ch,
            n,
            mode,
            lfe,
            a: Allocation {
                rate,
                ..Default::default()
            },
            range: [1.; 2],
            weights: Default::default(),
            seed: 0x6d2b79f5,
            join: [false; 5],
            e: Default::default(),
            phase: false,
            bands: vec![],
            coords: [[0.; 22]; 5],
            remat: [false; 4],
        }
    }
    // ETSI TS 102 366 E.1.3.1.8, most significant channel first. A
    // dependent channel replaces the same speaker in the core program.
    fn route(&mut self, map: Option<u16>, d: &mut Decoder) -> Option<()> {
        let mask = map.unwrap_or(
            [
                0xa000, 0x4000, 0xa000, 0xe000, 0xa100, 0xe100, 0xb800, 0xf800,
            ][self.mode]
                | u16::from(self.lfe),
        );
        // Speaker of each location, and of the right one in a pair.
        const SPEAKERS: [[mix::Speaker; 2]; 16] = [
            [mix::FL, 0],
            [mix::FC, 0],
            [mix::FR, 0],
            [mix::SL, 0],
            [mix::SR, 0],
            [mix::FLC, mix::FRC],
            [mix::BL, mix::BR],
            [mix::BC, 0],
            [11, 0],
            [mix::SL, mix::SR],
            [mix::BL, mix::BR],
            [12, 14],
            [13, 0],
            [12, 14],
            [mix::LFE, 0],
            [mix::LFE, 0],
        ];
        let mut j = 0;
        for bit in 0..16 {
            let loc = 0x8000 >> bit;
            if mask & loc == 0 {
                continue;
            }
            let pair = matches!(bit, 5 | 6 | 9 | 10 | 11 | 13);
            for k in 0..=usize::from(pair) {
                let slot = self.weights.get_mut(j)?;
                if d.suppress & loc == 0 {
                    *slot = if self.n == 1 && map.is_none() && bit == 1 {
                        mix::BOTH
                    } else {
                        mix::gains(SPEAKERS[bit][k])
                    };
                    for (sum, v) in d.level.iter_mut().zip(*slot) {
                        *sum += v
                    }
                }
                j += 1;
            }
        }
        d.locations = mask;
        (j == self.n + usize::from(self.lfe)).then_some(())
    }
    fn coupling(&mut self, b: &mut Bits) -> Option<()> {
        let n = self.n;
        let e = &mut self.e;
        if if e.active {
            e.change[e.block]
        } else {
            b.flag()?
        } {
            self.bands.clear();
            self.join.fill(false);
            if if e.active {
                e.coupled[e.block]
            } else {
                b.flag()?
            } {
                e.enhanced_coupling = e.active && b.flag()?;
                for j in 0..n {
                    self.join[j] = e.active && self.mode == 2 || b.flag()?
                }
                if e.enhanced_coupling {
                    self.phase = false;
                    // ETSI E.2.5. The first four sub-bands have six bins.
                    let bin = |k: usize| if k < 4 { 13 + 6 * k } else { 37 + 12 * (k - 4) };
                    let code = b.get(4)?;
                    let lo = match code {
                        0..=2 => 2 * code,
                        3..=12 => code + 2,
                        _ => code * 2 - 10,
                    };
                    let end = if e.spectral.start > 0 {
                        4 + (e.spectral.start - 37) / 12
                    } else {
                        7 + b.get(4)?
                    };
                    if lo >= end {
                        return None;
                    }
                    let explicit = b.flag()?;
                    self.ch[0].lo = bin(lo);
                    self.ch[0].end = bin(end);
                    self.bands.push(bin(lo));
                    for k in lo + 1..end {
                        if k >= 9 && explicit {
                            e.ecpl_joined[k] = b.flag()?
                        }
                        if !e.ecpl_joined[k] {
                            self.bands.push(bin(k))
                        }
                    }
                } else {
                    self.phase = self.mode == 2 && b.flag()?;
                    let lo = b.get(4)?;
                    let end = if e.spectral.start != 0 {
                        (e.spectral.start - 37) / 12
                    } else {
                        b.get(4)? + 3
                    };
                    if end <= lo {
                        return None;
                    }
                    self.ch[0].lo = 37 + lo * 12;
                    self.ch[0].end = 37 + end * 12;
                    self.bands.push(37 + lo * 12);
                    let custom = !e.active || b.flag()?;
                    for i in lo + 1..end {
                        if if custom {
                            !b.flag()?
                        } else {
                            matches!(i, 1..=7 | 9 | 12)
                        } {
                            self.bands.push(37 + i * 12)
                        }
                    }
                }
            } else {
                e.coordinates.fill(false);
                e.enhanced_coupling = false;
                e.leak = false;
                self.phase = false;
            }
        }
        if e.enhanced_coupling {
            b.skip(1)?;
            let first = self.join.iter().position(|&v| v)?;
            for j in 0..n {
                if !self.join[j] {
                    e.coordinates[j] = false;
                    continue;
                }
                let update = !e.coordinates[j] || b.flag()?;
                let reserved = j != first && (!e.coordinates[j] || b.flag()?);
                e.coordinates[j] = true;
                if update {
                    for gain in &mut self.coords[j][..self.bands.len()] {
                        // Table E.2.10 represents four mantissas per octave.
                        let v = b.get(5)?;
                        *gain = if v == 31 {
                            0.
                        } else {
                            [32., 27., 23., 19.][v % 4] * 2f64.powi(-5 - (v / 4) as i32)
                        };
                    }
                }
                if reserved {
                    b.skip(9 * (self.bands.len() - 1))?
                }
                if j != first {
                    b.skip(1)?
                }
            }
            return Some(());
        }
        if !self.bands.is_empty() {
            let mut changed = false;
            for j in 0..n {
                if !self.join[j] {
                    e.coordinates[j] = false
                }
                if self.join[j] && ((e.active && !e.coordinates[j]) || b.flag()?) {
                    e.coordinates[j] = true;
                    changed = true;
                    let master = b.get(2)? * 3;
                    for k in 0..self.bands.len() {
                        let e = b.get(4)?;
                        let v = b.get(4)?;
                        self.coords[j][k] = (if e == 15 {
                            v as f64 / 8.
                        } else {
                            1. + v as f64 / 16.
                        }) * 2f64.powi(2 - (master + e) as i32);
                    }
                }
            }
            if self.phase && changed {
                for k in 0..self.bands.len() {
                    self.coords[1][k] = self.coords[1][k].abs() * if b.flag()? { -1. } else { 1. }
                }
            }
        }
        Some(())
    }
    fn block(&mut self, b: &mut Bits, d: &mut Decoder, out: &mut Vec<Mixed>) -> Option<()> {
        let n = self.n;
        for c in &mut self.ch[1..=n] {
            c.short = (!self.e.active || self.e.short) && b.flag()?
        }
        for c in &mut self.ch[1..=n] {
            c.dither = (self.e.active && !self.e.dither) || b.flag()?
        }
        // Dynamic range gain, kept until the frame sends another value.
        for k in 0..if self.mode == 0 { 2 } else { 1 } {
            if b.flag()? {
                let v = b.get(8)? as i32;
                let exponent = ((v >> 5) ^ 4) - 4;
                self.range[k] = (32 + (v & 31)) as f64 / 64. * 2f64.powi(exponent + 1);
            }
        }
        if self.e.active {
            self.e.spectral.read(b, self.e.block == 0, n)?;
        }
        self.coupling(b)?;
        let coupled = !self.bands.is_empty();
        let start = usize::from(!coupled);
        let last = n + usize::from(self.lfe);
        let cutoff = if coupled {
            self.ch[0].lo
        } else if self.e.spectral.start != 0 {
            self.e.spectral.start
        } else {
            253
        };
        if self.mode == 2 && ((self.e.active && self.e.block == 0) || b.flag()?) {
            self.remat.fill(false);
            for (i, lo) in [13, 25, 37, 61].into_iter().enumerate() {
                if lo < cutoff {
                    self.remat[i] = b.flag()?
                }
            }
        }
        let mut strategy = [0usize; 7];
        for j in start..=last {
            strategy[j] = if self.e.active {
                self.e.exponents[self.e.block][j]
            } else {
                b.get(if j > n { 1 } else { 2 })?
            }
        }
        for j in 1..=n {
            if strategy[j] > 0 {
                let end = if self.join[j - 1] {
                    cutoff
                } else if self.e.spectral.uses(j - 1) {
                    self.e.spectral.start
                } else {
                    73 + 3 * b.get(6)?
                };
                if end > 253 {
                    return None;
                }
                self.ch[j].end = end;
            }
        }
        for j in start..=last {
            self.ch[j].exponents(b, strategy[j])?;
            if j > 0 && j <= n && strategy[j] > 0 {
                b.skip(2)?
            }
        }
        if (!self.e.active || self.e.allocation) && b.flag()? {
            self.a.info(b)?
        }
        if self.e.active {
            if self.e.snr != 0 && (self.e.block == 0 || b.flag()?) {
                self.a.snr = (b.get(6)? as i32 - 15) * 64;
                let mut fine = 0;
                for (k, c) in self.ch[start..=last].iter_mut().enumerate() {
                    if k == 0 || self.e.snr == 2 {
                        fine = b.get(4)? as i32 * 4
                    }
                    c.fine = fine;
                }
            }
            let gains = self.e.gains && b.flag()?;
            for c in &mut self.ch[start..=last] {
                c.gain = if gains {
                    (b.get(3)? as i32 + 1) * 128
                } else {
                    640
                }
            }
            if self.e.stream_type == 0 && b.flag()? {
                b.skip(10)?
            }
        } else if b.flag()? {
            self.a.snr = (b.get(6)? as i32 - 15) * 64;
            for c in &mut self.ch[start..=last] {
                c.fine = b.get(4)? as i32 * 4;
                c.gain = (1 + b.get(3)? as i32) * 128
            }
        }
        if coupled && ((self.e.active && !self.e.leak) || b.flag()?) {
            self.e.leak = true;
            self.a.fleak = 768 + b.get(3)? as i32 * 256;
            self.a.sleak = 768 + b.get(3)? as i32 * 256
        }
        if (!self.e.active || self.e.delta) && b.flag()? {
            let flags = (start..=n).map(|_| b.get(2)).collect::<Option<Vec<_>>>()?;
            for (c, f) in self.ch[start..=n].iter_mut().zip(flags) {
                if f == 3 {
                    return None;
                }
                if f != 0 {
                    c.delta.fill(0)
                }
                if f == 1 {
                    let mut pos = 0;
                    for _ in 0..=b.get(3)? {
                        pos += b.get(5)?;
                        let len = b.get(4)?;
                        let v = b.get(3)? as i32;
                        c.delta
                            .get_mut(pos..pos + len)?
                            .fill((v - if v < 4 { 4 } else { 3 }) * 128);
                        pos += len
                    }
                }
            }
        }
        if (!self.e.active || self.e.skip) && b.flag()? {
            let n = b.get(9)?;
            b.skip(n * 8)?
        }
        for c in &mut self.ch[start..=last] {
            self.a.assign(c)?
        }
        let mut grouped = Group::default();
        let mut read = false;
        for j in 1..=last {
            grouped.unpack(b, &mut self.ch[j], self.e.block)?;
            if self.ch[j].dither {
                for i in 0..self.ch[j].end {
                    if self.ch[j].bap[i] == 0 {
                        self.ch[j].coeff[i] = noise(&mut self.seed, self.ch[j].exp[i]);
                    }
                }
            }
            if j <= n && self.join[j - 1] {
                if !read {
                    grouped.unpack(b, &mut self.ch[0], self.e.block)?;
                    read = true
                }
                for (k, &lo) in self.bands.iter().enumerate() {
                    let hi = self.bands.get(k + 1).copied().unwrap_or(self.ch[0].end);
                    for i in lo..hi {
                        let shared = if self.ch[0].bap[i] == 0 && self.ch[j].dither {
                            noise(&mut self.seed, self.ch[0].exp[i])
                        } else {
                            self.ch[0].coeff[i]
                        };
                        self.ch[j].coeff[i] = shared * self.coords[j - 1][k]
                    }
                }
            }
        }
        for i in 0..4 {
            if self.remat[i] {
                let limits = [13, 25, 37, 61, 253];
                for k in limits[i]..limits[i + 1].min(self.ch[1].end.min(self.ch[2].end)) {
                    let l = self.ch[1].coeff[k];
                    let r = self.ch[2].coeff[k];
                    self.ch[1].coeff[k] = l + r;
                    self.ch[2].coeff[k] = l - r
                }
            }
        }
        self.e.spectral.apply(&mut self.ch[1..=n], &mut self.seed);
        let mut pcm = [[0f32; 10]; 256];
        for j in 1..=last {
            let c = &self.ch[j];
            let y = if c.short {
                // Two interleaved sets of 128 coefficients. Shift each half
                // by a quarter of a short window with odd reflection.
                let mut time = Vec::with_capacity(512);
                for side in 0..2 {
                    let v: Vec<_> = c.coeff[side..].iter().step_by(2).copied().collect();
                    let z = aac::inverse(&v);
                    for i in 0..256 {
                        let k = i + side * 128;
                        time.push(
                            0.5 * if (64..320).contains(&k) {
                                z[k - 64]
                            } else {
                                -z[(k + 192) % 256]
                            },
                        );
                    }
                }
                time
            } else {
                aac::inverse(&c.coeff)
            };
            let weights = self.weights[j - 1];
            let gain = -512. * self.range[usize::from(self.mode == 0 && j == 2)];
            for k in 0..256 {
                let v = d.delay[j - 1][k] + y[k] * gain * d.window[k];
                d.delay[j - 1][k] = y[k + 256] * gain * d.window[255 - k];
                let v = if self.e.active && j <= n {
                    d.transients[j - 1].sample(v)
                } else {
                    v
                };
                for t in 0..10 {
                    pcm[k][t] += v as f32 * weights[t]
                }
            }
        }
        out.extend_from_slice(&pcm);
        Some(())
    }
}
// ETSI TS 102 366 E.2.7. The latest signalled onset is sample 4092.
// Replay its signalling frame plus one block for transform overlap.
pub(super) fn preroll(unit: usize) -> usize {
    4096usize.div_ceil(unit) + 1
}

#[derive(Default)]
struct Transient {
    // A short delay line of original, pre-downmix samples. The longest
    // synthesis delay is 256 + 508 samples. Never feed a fade back into it.
    history: Vec<f64>,
    cursor: usize,
    events: Vec<Correction>,
}
struct Correction {
    remaining: usize,
    span: usize,
    lag: usize,
}
impl Transient {
    fn schedule(&mut self, onset: usize, extension: usize) {
        // The affected interval begins one block before the onset block.
        let pre = 256 + onset % 256;
        self.events.push(Correction {
            remaining: onset,
            span: pre + extension + 256,
            lag: 256 + pre - extension,
        });
    }
    fn sample(&mut self, x: f64) -> f64 {
        if self.history.is_empty() {
            self.history.resize(768, 0.);
        }
        let mut value = x;
        for event in &mut self.events {
            let n = event.remaining;
            if n == 0 {
                continue;
            }
            event.remaining -= 1;
            if n > event.span {
                continue;
            }
            let phase = if n <= 128 {
                (n - 1) as f64 / 127.
            } else {
                ((event.span - n) as f64 / 255.).min(1.)
            };
            let blend = 0.5 - 0.5 * (std::f64::consts::PI * phase).cos();
            let prior = self.history[(self.cursor + 768 - event.lag) % 768];
            value += (prior - value) * blend;
        }
        self.history[self.cursor] = x;
        self.cursor = (self.cursor + 1) % 768;
        value
    }
}

pub(super) struct Decoder {
    transients: [Transient; 5],
    extensions: Vec<Decoder>,
    suppress: u16,
    locations: u16,
    /// Sum of all downmix gains in this frame.
    level: [f32; 2],
    delay: [[f64; 256]; 6],
    window: Vec<f64>,
}
impl Default for Decoder {
    fn default() -> Self {
        Self {
            transients: Default::default(),
            extensions: vec![],
            suppress: 0,
            locations: 0,
            level: [0.; 2],
            delay: [[0.; 256]; 6],
            window: aac::window(256, true),
        }
    }
}
pub(super) fn dependent(data: &[u8]) -> bool {
    data.starts_with(&[11, 119])
        && data.len() >= 6
        && data[2] >> 6 == 1
        && (11..=16).contains(&(data[5] >> 3))
}
/// The same data with the higher byte of each word first. Samples for a
/// digital output have it second.
pub(super) fn ordered(data: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    if data.starts_with(&[0x77, 0x0b]) {
        return data.chunks_exact(2).flat_map(|w| [w[1], w[0]]).collect();
    }
    data.into()
}
pub(super) fn header(data: &[u8]) -> Option<(usize, usize)> {
    if dependent(data) || (data.get(5)? >> 3 > 10 && data[2] & 0x38 != 0) {
        return None;
    }
    component(data)
}
fn component(data: &[u8]) -> Option<(usize, usize)> {
    if !data.starts_with(&[11, 119]) {
        return None;
    }
    let id = *data.get(5)? >> 3;
    if (11..=16).contains(&id) {
        let size = 2 * ((u16::from_be_bytes([data[2], data[3]]) as usize & 2047) + 1);
        if size < 7 || data[2] >> 6 == 3 {
            return None;
        }
        let rate = *[48000, 44100, 32000].get((data[4] >> 6) as usize)?;
        return Some((rate, size));
    }
    if id > 10 {
        return None;
    }
    let code = data[4] as usize;
    let rate = *[48000, 44100, 32000].get(code >> 6)?;
    let kb = *[
        32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640,
    ]
    .get((code & 63) >> 1)?;
    Some((
        rate,
        2 * (kb * 96000 / rate + if rate == 44100 { code & 1 } else { 0 }),
    ))
}
// Group only immediately following extension frames. The same duration
// and sample rate apply to every substream of this presentation interval.
pub(super) fn extension_size(data: &[u8], id: usize, rate: usize, samples: usize) -> Option<usize> {
    if !dependent(data) || id >= 8 || ((data[2] >> 3) & 7) as usize != id {
        return None;
    }
    let (r, n) = component(data)?;
    (r == rate && samples == unit(data)?).then_some(n)
}
impl Decoder {
    pub(super) fn frame(&mut self, data: &[u8], out: &mut Pcm) -> Option<()> {
        let (rate, n) = header(data)?;
        let samples = unit(data)?;
        let mut rest = data.get(n..)?;
        let mut parts = Vec::new();
        while !rest.is_empty() {
            let size = extension_size(rest, parts.len(), rate, samples)?;
            parts.push(rest.get(..size)?);
            rest = &rest[size..];
        }
        self.extensions.resize_with(parts.len(), Self::default);
        self.suppress = 0;
        self.level = [0.; 2];
        let (mut all, mut mix) = (vec![], vec![]);
        for (part, dec) in parts.iter().zip(&mut self.extensions) {
            dec.suppress = 0;
            dec.level = self.level;
            let at = mix.len();
            dec.single(part, &mut mix)?;
            if mix.len() != at + samples || self.suppress & dec.locations != 0 {
                return None;
            }
            self.suppress |= dec.locations;
            self.level = dec.level;
        }
        self.single(&data[..n], &mut all)?;
        if all.len() != samples {
            return None;
        }
        for ext in mix.chunks_exact(samples) {
            for (dst, src) in all.iter_mut().zip(ext) {
                for (dst, src) in dst.iter_mut().zip(src) {
                    *dst += src
                }
            }
        }
        let scale = mix::headroom(std::iter::once(self.level));
        if scale < 1. {
            for v in &mut all {
                v[0] *= scale;
                v[1] *= scale
            }
        }
        // Left, centre and right are the locations at the top, those at the
        // side stand in three places.
        let places = self.locations | self.suppress;
        if places & 0x1840 == 0 {
            all.iter_mut().for_each(mix::beside)
        }
        out.add(places & !0xa000 != 0 && places != 0x4000, all);
        Some(())
    }
    fn single(&mut self, data: &[u8], out: &mut Vec<Mixed>) -> Option<()> {
        let mut b = Bits::new(data);
        if *data.get(5)? >> 3 > 10 {
            return self.enhanced(&mut b, out);
        }
        b.skip(40)?;
        b.skip(5)?;
        b.skip(3)?;
        let mode = b.get(3)?;
        if mode & 1 != 0 && mode != 1 {
            b.skip(2)?
        }
        if mode & 4 != 0 {
            b.skip(2)?
        }
        if mode == 2 {
            b.skip(2)?
        }
        let lfe = b.flag()?;
        let mut f = Frame::new(mode, lfe, (data[4] >> 6) as usize);
        f.route(None, self)?;
        f.seed ^= u16::from_be_bytes([data[2], data[3]]) as u32;
        for _ in 0..if mode == 0 { 2 } else { 1 } {
            b.skip(5)?;
            for n in [8, 8, 7] {
                if b.flag()? {
                    b.skip(n)?
                }
            }
        }
        b.skip(2)?;
        for _ in 0..2 {
            if b.flag()? {
                b.skip(14)?
            }
        }
        if b.flag()? {
            let len = 1 + b.get(6)?;
            b.skip(len * 8)?
        }
        for _ in 0..6 {
            f.block(&mut b, self, out)?
        }
        Some(())
    }
}
pub(super) fn decode(m: &mut Media, data: &[u8]) -> Option<()> {
    crate::packets::decode(m, data)
}
impl Decoder {
    fn enhanced(&mut self, b: &mut Bits, out: &mut Vec<Mixed>) -> Option<()> {
        let stream_type = (b.data[2] >> 6) as usize;
        b.skip(32)?;
        let rate = b.get(2)?;
        if rate == 3 {
            return None;
        }
        let count = [1, 2, 3, 6][b.get(2)?];
        let mode = b.get(3)?;
        let lfe = b.flag()?;
        let mut f = Frame::new(mode, lfe, rate);
        f.seed ^= u16::from_be_bytes(b.data.get(b.data.len() - 2..)?.try_into().ok()?) as u32;
        let n = f.n;
        b.skip(5)?;
        for _ in 0..if mode == 0 { 2 } else { 1 } {
            b.skip(5)?;
            if b.flag()? {
                b.skip(8)?
            }
        }
        let map = if stream_type == 1 && b.flag()? {
            Some(b.get(16)? as u16)
        } else {
            None
        };
        f.route(map, self)?;
        f.e.stream_type = stream_type;
        if b.flag()? {
            // E.1.2.2 mixing metadata is variable length. Consume it
            // independently of the player's fixed stereo mix policy.
            if mode > 2 {
                b.skip(2)?
            }
            if mode > 2 && mode & 1 != 0 {
                b.skip(6)?
            }
            if mode & 4 != 0 {
                b.skip(6)?
            }
            if lfe && b.flag()? {
                b.skip(5)?
            }
            if stream_type == 0 {
                for _ in 0..2 + usize::from(mode == 0) {
                    if b.flag()? {
                        b.skip(6)?
                    }
                }
                match b.get(2)? {
                    1 => b.skip(5)?,
                    2 => b.skip(12)?,
                    3 => {
                        let bytes = b.get(5)? + 2;
                        b.skip(bytes * 8)?
                    }
                    _ => {}
                }
                if mode < 2 {
                    for _ in 0..2 - mode {
                        if b.flag()? {
                            b.skip(14)?
                        }
                    }
                }
                if b.flag()? {
                    for _ in 0..count {
                        if count == 1 || b.flag()? {
                            b.skip(5)?
                        }
                    }
                }
            }
        }
        if b.flag()? {
            b.skip(5)?;
            if mode == 2 {
                b.skip(4)?
            }
            if mode >= 6 {
                b.skip(2)?
            }
            for _ in 0..if mode == 0 { 2 } else { 1 } {
                if b.flag()? {
                    b.skip(8)?
                }
            }
            b.skip(1)?
        }
        if stream_type == 0 && count != 6 {
            b.skip(1)?
        }
        if stream_type == 2 && (count == 6 || b.flag()?) {
            b.skip(6)?
        }
        if b.flag()? {
            let len = 1 + b.get(6)?;
            b.skip(8 * len)?
        }
        let explicit = count != 6 || b.flag()?;
        let aht = count == 6 && b.flag()?;
        let e = &mut f.e;
        e.active = true;
        for k in [9, 11, 13, 15, 16, 17, 19, 20, 21] {
            e.ecpl_joined[k] = true
        }
        e.snr = b.get(2)?;
        let transient = b.flag()?;
        if e.snr == 3 {
            return None;
        }
        e.short = b.flag()?;
        e.dither = b.flag()?;
        e.allocation = b.flag()?;
        e.gains = b.flag()?;
        e.delta = b.flag()?;
        e.skip = b.flag()?;
        let atten = b.flag()?;
        if mode > 1 {
            for i in 0..count {
                e.change[i] = i == 0 || b.flag()?;
                e.coupled[i] = if e.change[i] {
                    b.flag()?
                } else {
                    e.coupled[i - 1]
                };
            }
        }
        if explicit {
            for i in 0..count {
                for j in usize::from(!e.coupled[i])..=n {
                    e.exponents[i][j] = b.get(2)?
                }
            }
        } else {
            for j in usize::from(!e.coupled.contains(&true))..=n {
                let row = STRATEGY[b.get(5)?];
                for i in 0..count {
                    e.exponents[i][j] = row[i]
                }
            }
        }
        if lfe {
            for i in 0..count {
                e.exponents[i][n + 1] = b.get(1)?
            }
        }
        if stream_type == 0 && (count == 6 || b.flag()?) {
            b.skip(n * 5)?
        }
        if aht {
            for j in 0..=n + usize::from(lfe) {
                if j == 0 && (!e.coupled.iter().all(|v| *v) || e.change[1..].contains(&true)) {
                    continue;
                }
                if e.exponents[1..].iter().all(|row| row[j] == 0) && b.flag()? {
                    f.ch[j].hybrid = Some(Vec::new())
                }
            }
        }
        if e.snr == 0 {
            f.a.snr = (b.get(6)? as i32 - 15) * 64;
            let fine = b.get(4)? as i32 * 4;
            for c in &mut f.ch {
                c.fine = fine
            }
        }
        if transient {
            for state in &mut self.transients[..n] {
                if b.flag()? {
                    state.schedule(b.get(10)? * 4, b.get(8)?);
                }
            }
        }
        if atten {
            e.spectral.attenuations(b, n)?
        }
        if count != 1 && b.flag()? {
            // ETSI TS 102 366 E.1.3.2.27. Sequential decoding already
            // locates each block. Skip the optional bit offsets, whose
            // width changes at powers of two in 16-bit words.
            let words = b.data.len() / 2;
            let width = 4 + (usize::BITS - words.checked_sub(1)?.leading_zeros()) as usize;
            b.skip((count - 1) * width)?;
        }
        for state in &mut self.transients[n..] {
            *state = Default::default()
        }
        f.a.slow = 19;
        f.a.fast = 83;
        f.a.sgain = 1240;
        f.a.knee = 2304;
        f.a.floor = -2048;
        for i in 0..count {
            f.e.block = i;
            f.block(b, self, out)?
        }
        for state in &mut self.transients[..n] {
            state.events.retain(|e| e.remaining > 0)
        }
        Some(())
    }
}

// Use the transmitted frame checksum as part of the dither seed. The
// sequence is independent of seek history and unrelated between channels.
fn noise(seed: &mut u32, exp: i32) -> f64 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (*seed as i32 as f64) * 2f64.powi(-31 - exp) * std::f64::consts::FRAC_1_SQRT_2
}
pub(super) fn unit(data: &[u8]) -> Option<usize> {
    component(data)?;
    Some(if data[5] >> 3 <= 10 {
        1536
    } else {
        [256, 512, 768, 1536][(data[4] as usize >> 4) & 3]
    })
}
