// MPEG-4 AAC: Main, Low Complexity and Long Term Prediction profiles with
// 1024 or 960 coefficients and any channel arrangement.
use super::{
    LIMIT, Media,
    bits::Bits,
    coeff::{BAND128, BAND1024},
    mix::{self, Speaker},
    sbr::{self, Sbr},
};
use std::{
    f64::consts::PI,
    sync::{LazyLock, Mutex},
};
pub const RATES: [usize; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];
pub fn header(b: &[u8]) -> Option<(usize, usize, usize, usize)> {
    let h = b.get(..7)?;
    // Main, LC and LTP. Scalable sampling rate streams are not decoded.
    if h[0] != 255 || h[1] & 246 != 240 || h[2] >> 6 == 2 {
        return None;
    }
    let idx = (h[2] >> 2 & 15) as usize;
    let nc = ((h[2] & 1) * 4 + (h[3] >> 6)) as usize;
    let len = ((h[3] & 3) as usize * 2048 + h[4] as usize * 8 + (h[5] >> 5) as usize) as usize;
    // With a checksum the positions of additional blocks follow the header.
    let start = if h[1] & 1 == 0 { 7 + 2 * blocks(b) } else { 7 };
    (idx < 13 && len > start).then_some((idx, nc, start, len))
}
/// Raw data blocks in an ADTS frame.
pub(super) fn blocks(b: &[u8]) -> usize {
    (b[6] & 3) as usize + 1
}
const FC: Speaker = mix::FC;
const NO: Speaker = mix::NONE;
const FRONT: [Speaker; 2] = [mix::FL, mix::FR];
const SIDE: [Speaker; 2] = [mix::SL, mix::SR];
const BACK: [Speaker; 2] = [mix::BL, mix::BR];
const HIGH: [Speaker; 2] = [12, 14];
const SINGLE: usize = 0;
const PAIR: usize = 1;
const COUPLING: usize = 2;
const LOW: usize = 3;
type Element = (usize, [Speaker; 2]);
const CENTRE: Element = (SINGLE, [FC, NO]);
const SUB: Element = (LOW, [mix::LFE, NO]);
/// Elements of the predefined channel configurations. Configuration 7 has
/// wide front channels on paper, but encoders store the usual 7.1 in it.
fn standard(config: usize) -> Option<&'static [Element]> {
    Some(match config {
        1 => &[CENTRE],
        2 => &[(PAIR, FRONT)],
        3 => &[CENTRE, (PAIR, FRONT)],
        4 => &[CENTRE, (PAIR, FRONT), (SINGLE, [mix::BC, NO])],
        5 => &[CENTRE, (PAIR, FRONT), (PAIR, BACK)],
        6 => &[CENTRE, (PAIR, FRONT), (PAIR, BACK), SUB],
        7 | 12 => &[CENTRE, (PAIR, FRONT), (PAIR, SIDE), (PAIR, BACK), SUB],
        11 => &[
            CENTRE,
            (PAIR, FRONT),
            (PAIR, BACK),
            (SINGLE, [mix::BC, NO]),
            SUB,
        ],
        13 => &[
            CENTRE,
            (PAIR, [mix::FLC, mix::FRC]),
            (PAIR, FRONT),
            (PAIR, SIDE),
            (PAIR, BACK),
            (SINGLE, [mix::BC, NO]),
            SUB,
            SUB,
            (SINGLE, [13, NO]),
            (PAIR, HIGH),
            (PAIR, HIGH),
            (SINGLE, [11, NO]),
            (PAIR, [15, 17]),
            (SINGLE, [16, NO]),
            (SINGLE, [NO, NO]),
            (PAIR, [NO, NO]),
        ],
        14 => &[CENTRE, (PAIR, FRONT), (PAIR, BACK), SUB, (PAIR, HIGH)],
        _ => return None,
    })
}
#[derive(Clone, PartialEq, Debug)]
struct Place {
    kind: usize,
    tag: Option<usize>,
    weights: [[f32; 2]; 2],
}
fn places(elements: &[Element], tags: &[usize]) -> Vec<Place> {
    let count = |e: &Element| if e.0 == PAIR { 2 } else { 1 };
    let speakers: Vec<_> = elements
        .iter()
        .flat_map(|e| &e.1[..count(e)])
        .copied()
        .collect();
    let mut weights = mix::weights(&speakers).into_iter();
    elements
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let mut w = [[0.; 2]; 2];
            for v in &mut w[..count(e)] {
                *v = weights.next().unwrap_or_default()
            }
            Place {
                kind: e.0,
                tag: tags.get(i).copied(),
                weights: w,
            }
        })
        .collect()
}
/// Program config element: an arbitrary list of tagged elements.
fn program(r: &mut Bits) -> Option<Vec<Place>> {
    // Tag, profile and rate.
    r.skip(10)?;
    let mut counts = [0; 6];
    for (n, bits) in counts.iter_mut().zip([4, 4, 4, 2, 3, 4]) {
        *n = r.get(bits)?
    }
    for bits in [4, 4, 3] {
        if r.flag()? {
            r.skip(bits)?
        }
    }
    let (mut elements, mut tags) = (vec![], vec![]);
    for (row, &n) in counts[..3].iter().enumerate() {
        let mut list = vec![];
        for _ in 0..n {
            list.push((r.flag()? as usize, r.get(4)?))
        }
        let total: usize = list.iter().map(|e| e.0 + 1).sum();
        // An odd channel is the front or rear centre.
        let mut left = total;
        let mut side = 0;
        for (kind, tag) in list {
            let pair = [FRONT, SIDE, BACK][row];
            let speakers = if kind == PAIR {
                left -= 2;
                pair
            } else {
                left -= 1;
                if row == 0 && total % 2 == 1 && left == total - 1 {
                    [FC, NO]
                } else if row == 2 && total % 2 == 1 && left == 0 {
                    [mix::BC, NO]
                } else {
                    side += 1;
                    [pair[(side - 1) % 2], NO]
                }
            };
            elements.push((kind, speakers));
            tags.push(tag);
        }
    }
    for _ in 0..counts[3] {
        elements.push(SUB);
        tags.push(r.get(4)?);
    }
    r.skip(4 * counts[4] + 5 * counts[5])?;
    r.pos = r.pos.next_multiple_of(8);
    let n = r.get(8)?;
    r.skip(8 * n)?;
    (!elements.is_empty()).then(|| places(&elements, &tags))
}
/// Decoder parameters of a stream besides its rate.
#[derive(Clone, PartialEq, Debug)]
struct Setup {
    object: usize,
    /// Coefficients of a long window.
    frame: usize,
    /// Explicitly signalled band replication, and whether it keeps the rate.
    replicated: Option<bool>,
    half: bool,
    places: Vec<Place>,
}
/// Containers pass a single number along with every packet. Values up to 14
/// are channel configurations of plain LC streams, others select a setup.
static SETUPS: Mutex<Vec<Setup>> = Mutex::new(vec![]);
const REGISTERED: usize = 256;
impl Setup {
    fn plain(config: usize) -> Option<Self> {
        Some(Self {
            object: 2,
            frame: 1024,
            replicated: None,
            half: false,
            places: match config {
                0 => vec![],
                _ => places(standard(config)?, &[]),
            },
        })
    }
    fn of(code: usize) -> Option<Self> {
        match code.checked_sub(REGISTERED) {
            None => Self::plain(code),
            Some(i) => SETUPS.lock().ok()?.get(i).cloned(),
        }
    }
    fn code(self, config: usize) -> Option<usize> {
        if config > 0 && Self::plain(config).as_ref() == Some(&self) {
            return Some(config);
        }
        let mut all = SETUPS.lock().ok()?;
        let i = all.iter().position(|s| *s == self).or_else(|| {
            all.push(self);
            (all.len() < 4096).then_some(all.len() - 1)
        })?;
        Some(REGISTERED + i)
    }
}
#[derive(Clone)]
struct Windows {
    seq: usize,
    kbd: bool,
    max: usize,
    groups: Vec<usize>,
    edges: &'static [usize],
    /// Distance between short windows.
    step: usize,
    /// Main profile prediction flags and the reset group.
    predict: Option<Vec<bool>>,
    reset: usize,
    /// Long term prediction may be present, in either channel of a pair.
    predicted: bool,
    ltp: Option<Ltp>,
}
#[derive(Clone)]
struct Ltp {
    lag: usize,
    gain: f64,
    used: Vec<bool>,
}
impl Ltp {
    fn parse(r: &mut Bits, max: usize) -> Option<Self> {
        let lag = r.get(11)?;
        let gain = [
            0.570829, 0.696616, 0.813004, 0.911304, 0.984900, 1.067894, 1.194601, 1.369533,
        ][r.get(3)?];
        let mut used = vec![];
        for _ in 0..max.min(40) {
            used.push(r.flag()?)
        }
        Some(Self { lag, gain, used })
    }
}
const PREDICTED: [usize; 13] = [33, 33, 38, 40, 40, 40, 41, 41, 37, 37, 37, 34, 34];
/// The shorter transforms use the same bands up to their length.
static BANDS: LazyLock<Vec<[&'static [usize]; 4]>> = LazyLock::new(|| {
    let cut = |edges: &'static [usize], n: usize| -> &'static [usize] {
        let mut v: Vec<_> = edges.iter().copied().filter(|&e| e < n).collect();
        v.push(n);
        Box::leak(v.into_boxed_slice())
    };
    (0..13)
        .map(|i| {
            [
                BAND1024[i],
                BAND128[i],
                cut(BAND1024[i], 960),
                cut(BAND128[i], 120),
            ]
        })
        .collect()
});
#[derive(Clone, Copy)]
struct Context {
    idx: usize,
    object: usize,
    frame: usize,
}
impl Windows {
    fn parse(r: &mut Bits, c: Context) -> Option<Self> {
        // A reserved bit which some encoders set.
        r.skip(1)?;
        let seq = r.get(2)?;
        let kbd = r.flag()?;
        let short = seq == 2;
        let max = r.get(if short { 4 } else { 6 })?;
        let edges = BANDS[c.idx][usize::from(short) + if c.frame == 960 { 2 } else { 0 }];
        let mut w = Self {
            seq,
            kbd,
            max,
            groups: vec![1],
            edges,
            step: c.frame / 8,
            predict: None,
            reset: 0,
            predicted: false,
            ltp: None,
        };
        if max >= edges.len() {
            return None;
        }
        if short {
            for _ in 0..7 {
                if r.flag()? {
                    *w.groups.last_mut()? += 1
                } else {
                    w.groups.push(1)
                }
            }
        } else if r.flag()? {
            match c.object {
                1 => {
                    if r.flag()? {
                        w.reset = r.get(5)?;
                        if !(1..=30).contains(&w.reset) {
                            return None;
                        }
                    }
                    let mut used = vec![];
                    for _ in 0..max.min(PREDICTED[c.idx]) {
                        used.push(r.flag()?)
                    }
                    w.predict = Some(used)
                }
                4 => {
                    w.predicted = true;
                    if r.flag()? {
                        w.ltp = Some(Ltp::parse(r, max)?)
                    }
                }
                _ => return None,
            }
        }
        Some(w)
    }
    fn bands(&self) -> Vec<(usize, usize, usize)> {
        let mut v = vec![];
        let mut base = 0;
        for (i, &count) in self.groups.iter().enumerate() {
            for j in 0..self.max {
                for win in base..base + count {
                    v.push((
                        i * self.max + j,
                        win * self.step + self.edges[j],
                        win * self.step + self.edges[j + 1],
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
    fn parse(r: &mut Bits, c: Context, common: Option<&Windows>, rng: &mut u32) -> Option<Self> {
        let mut sf = r.get(8)? as i32;
        let w = match common {
            Some(v) => v.clone(),
            None => Windows::parse(r, c)?,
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
                [9, 9, 10, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14][c.idx]
            } else {
                [31, 31, 34, 40, 42, 51, 46, 46, 42, 42, 42, 39, 39][c.idx]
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
                    if order > if short { 7 } else { 20 } {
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
                        let bound = |s: usize| win * w.step + w.edges[s.min(w.max).min(limit)];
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
                    let v = POWERS
                        .get(q[j].unsigned_abs() as usize)
                        .copied()
                        .unwrap_or_default();
                    x[j] = if q[j] < 0 { -v } else { v } * gain[i]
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
    /// Undo temporal noise shaping, or apply it to a prediction.
    fn filter(&self, x: &mut [f64; 1024], forward: bool) {
        for f in &self.filters {
            let slice = &mut x[f.start..f.end];
            if f.reverse {
                slice.reverse()
            }
            for step in 0..slice.len() {
                let j = if forward {
                    slice.len() - 1 - step
                } else {
                    step
                };
                for k in 0..j.min(f.lpc.len()) {
                    let v = f.lpc[k] * slice[j - 1 - k];
                    slice[j] += if forward { v } else { -v }
                }
            }
            if f.reverse {
                slice.reverse()
            }
        }
    }
}
static POWERS: LazyLock<Vec<f64>> =
    LazyLock::new(|| (0..8208).map(|i| (i as f64).powf(4. / 3.)).collect());
/// Backward adaptive predictor of one Main profile coefficient, computed with
/// 16-bit floating point state (ISO/IEC 13818-7, 13.3).
#[derive(Clone)]
struct Predictor {
    r: [f32; 2],
    cor: [f32; 2],
    var: [f32; 2],
}
impl Default for Predictor {
    fn default() -> Self {
        Self {
            r: [0.; 2],
            cor: [0.; 2],
            var: [1.; 2],
        }
    }
}
impl Predictor {
    fn run(&mut self, x: &mut f64, used: bool) {
        let cut = |v: f32| f32::from_bits(v.to_bits() & 0xffff0000);
        let near = |v: f32| f32::from_bits(v.to_bits().wrapping_add(0x8000) & 0xffff0000);
        let even = |v: f32| {
            let b = v.to_bits();
            f32::from_bits(b.wrapping_add(0x7fff + (b >> 16 & 1)) & 0xffff0000)
        };
        const A: f32 = 0.953125;
        const DECAY: f32 = 0.90625;
        let k: [f32; 2] = std::array::from_fn(|i| {
            if self.var[i] > 1. {
                self.cor[i] * even(A / self.var[i])
            } else {
                0.
            }
        });
        let [r0, r1] = self.r;
        if used {
            *x += near(k[0] * r0 + k[1] * r1) as f64
        }
        let e0 = *x as f32;
        let e1 = e0 - k[0] * r0;
        self.cor[1] = cut(DECAY * self.cor[1] + r1 * e1);
        self.var[1] = cut(DECAY * self.var[1] + 0.5 * (r1 * r1 + e1 * e1));
        self.cor[0] = cut(DECAY * self.cor[0] + r0 * e0);
        self.var[0] = cut(DECAY * self.var[0] + 0.5 * (r0 * r0 + e0 * e0));
        self.r = [cut(A * e0), cut(A * (r0 - k[0] * e0))];
    }
}
/// Coupling channel: a spectrum or signal added to other elements.
struct Coupling {
    /// Before noise shaping, before the transform, or 3 for after it.
    point: usize,
    /// Kind, tag and channel selection of each target.
    targets: Vec<(usize, usize, usize)>,
    gains: Vec<Vec<f64>>,
    source: Channel,
    signal: Vec<f32>,
}
impl Coupling {
    fn parse(r: &mut Bits, c: Context, rng: &mut u32) -> Option<Self> {
        let independent = r.flag()?;
        let mut targets = vec![];
        let mut lists = 0;
        for _ in 0..=r.get(3)? {
            let kind = r.get(1)?;
            let tag = r.get(4)?;
            let select = if kind == PAIR { r.get(2)? } else { 2 };
            lists += if select == 3 { 2 } else { 1 };
            targets.push((kind, tag, select));
        }
        let late = r.flag()?;
        let point = match (independent, late) {
            (true, _) => 3,
            (_, late) => late as usize,
        };
        let sign = r.flag()?;
        let scale = [0.125, 0.25, 0.5, 1.][r.get(2)?];
        let source = Channel::parse(r, c, None, rng)?;
        let mut gains = vec![];
        for list in 0..lists {
            let mut gain = 0;
            let mut value = 1.;
            let common = if list == 0 || point == 3 {
                true
            } else {
                r.flag()?
            };
            if list > 0 && common {
                gain = r.code(17)? as i32 - 60;
                value = 2f64.powf(-scale * gain as f64)
            }
            let mut bands = vec![value; source.books.len().max(1)];
            if !common {
                for (band, &book) in bands.iter_mut().zip(&source.books) {
                    if book != 0 {
                        let delta = r.code(17)? as i32 - 60;
                        if delta != 0 {
                            gain += delta;
                            let (t, s) = if sign {
                                (gain >> 1, if gain & 1 != 0 { -1. } else { 1. })
                            } else {
                                (gain, 1.)
                            };
                            value = s * 2f64.powf(-scale * t as f64)
                        }
                    }
                    *band = value
                }
            }
            gains.push(bands)
        }
        Some(Self {
            point,
            targets,
            gains,
            source,
            signal: vec![],
        })
    }
    /// Gains for one channel of an element.
    fn lists(&self, kind: usize, tag: usize, ch: usize) -> Vec<&Vec<f64>> {
        let mut v = vec![];
        let mut i = 0;
        for &(k, t, select) in &self.targets {
            if (k, t) == (kind, tag) {
                let own = match select {
                    0 => true,
                    3 => true,
                    1 => ch == 1,
                    _ => ch == 0,
                };
                if own {
                    v.extend(self.gains.get(i + usize::from(select == 3 && ch == 1)))
                }
            }
            i += if select == 3 { 2 } else { 1 }
        }
        v
    }
    fn spectrum(&self, lists: &[&Vec<f64>], x: &mut [f64; 1024]) {
        for gain in lists {
            for (i, start, end) in self.source.w.bands() {
                if self.source.books[i] != 0 {
                    for j in start..end {
                        x[j] += gain[i] * self.source.x[j]
                    }
                }
            }
        }
    }
}
/// The standard windows are used in every frame.
static WINDOWS: LazyLock<Vec<Vec<f64>>> = LazyLock::new(|| {
    [1024, 128, 960, 120]
        .into_iter()
        .flat_map(|n| [window(n, false), window(n, true)])
        .collect()
});
fn shape(frame: usize, short: bool, kbd: bool) -> &'static [f64] {
    &WINDOWS[usize::from(kbd) + if short { 2 } else { 0 } + if frame == 960 { 4 } else { 0 }]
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
            * if n == 128 || n == 120 {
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
pub(super) use super::mdct::inverse;
/// Filter bank and prediction state of one channel.
#[derive(Default)]
struct State {
    last: Vec<f64>,
    shape: bool,
    predictors: Vec<Predictor>,
    /// Two frames of output for long term prediction.
    output: Vec<f64>,
}
impl State {
    fn predict(&mut self, ch: &mut Channel, c: Context) {
        if c.object != 1 {
            return;
        }
        let w = &ch.w;
        if w.seq == 2 || self.predictors.is_empty() {
            self.predictors = vec![Default::default(); 672];
        }
        if w.seq == 2 {
            return;
        }
        for sfb in 0..PREDICTED[c.idx].min(w.edges.len() - 1) {
            let used = w
                .predict
                .as_ref()
                .is_some_and(|p| p.get(sfb) == Some(&true));
            for k in w.edges[sfb]..w.edges[sfb + 1] {
                if let Some(p) = self.predictors.get_mut(k) {
                    p.run(&mut ch.x[k], used)
                }
            }
        }
        if w.reset != 0 {
            for p in self.predictors.iter_mut().skip(w.reset - 1).step_by(30) {
                *p = Default::default()
            }
        }
    }
    // Predict the spectrum from earlier output, which overlaps this frame.
    fn long_term(&self, ch: &mut Channel, frame: usize) {
        let (Some(ltp), false) = (&ch.w.ltp, ch.w.seq == 2) else {
            return;
        };
        if self.output.len() != 2 * frame || self.last.len() != frame {
            return;
        }
        let known = 2 * frame - ltp.lag.min(2 * frame);
        let mut y: Vec<_> = self.output[known..]
            .iter()
            .chain(&self.last)
            .take(2 * frame)
            .map(|v| v * ltp.gain)
            .collect();
        y.resize(2 * frame, 0.);
        self.window(&mut y, &ch.w, frame);
        let mut x = [0.; 1024];
        x[..frame].copy_from_slice(&super::mdct::forward(&y));
        ch.filter(&mut x, true);
        for (sfb, _) in ltp.used.iter().enumerate().filter(|v| *v.1) {
            for k in ch.w.edges[sfb]..ch.w.edges[sfb + 1] {
                ch.x[k] += x[k]
            }
        }
    }
    // Slopes of a long, start or stop window.
    fn window(&self, y: &mut [f64], w: &Windows, frame: usize) {
        for side in 0..2 {
            let short = w.seq == if side == 0 { 3 } else { 1 };
            let win = shape(frame, short, if side == 0 { self.shape } else { w.kbd });
            let flat = (frame - win.len()) / 2;
            for i in 0..frame {
                let j = if side == 0 { i } else { 2 * frame - 1 - i };
                y[j] *= if i < flat {
                    0.
                } else {
                    win.get(i - flat).copied().unwrap_or(1.)
                }
            }
        }
    }
    fn render(&mut self, ch: &Channel, c: Context) -> Vec<f32> {
        let n = c.frame;
        let mut y = vec![0.; 2 * n];
        if ch.w.seq == 2 {
            let step = n / 8;
            for i in 0..8 {
                let v = super::mdct::inverse(&ch.x[i * step..(i + 1) * step]);
                let a = shape(n, true, if i == 0 { self.shape } else { ch.w.kbd });
                let b = shape(n, true, ch.w.kbd);
                let at = (n - step) / 2 + i * step;
                for j in 0..step {
                    y[at + j] += v[j] * a[j];
                    y[at + step + j] += v[step + j] * b[step - 1 - j]
                }
            }
        } else {
            y = super::mdct::inverse(&ch.x[..n]);
            self.window(&mut y, &ch.w, n);
        }
        self.shape = ch.w.kbd;
        self.last.resize(n, 0.);
        for (v, old) in y.iter_mut().zip(&self.last) {
            *v += old
        }
        self.last.copy_from_slice(&y[n..]);
        y.truncate(n);
        let samples = y.iter().map(|v| (v / 32768.) as f32).collect();
        if c.object == 4 {
            self.output.resize(2 * n, 0.);
            self.output.drain(..n);
            self.output.extend(y);
        }
        samples
    }
}
#[derive(Default)]
struct Track {
    kind: usize,
    tag: usize,
    ch: [State; 2],
    sbr: Sbr,
}
struct Parsed {
    kind: usize,
    tag: usize,
    ch: Vec<Channel>,
    sbr: Option<Vec<sbr::Data>>,
}
#[derive(Default)]
pub struct Decoder {
    tracks: Vec<Track>,
    setup: Option<(usize, Setup)>,
    /// Output has twice the core rate.
    pub enhanced: bool,
    /// The stream began without band replication.
    basic: bool,
    rng: u32,
    /// Channels in the latest packet, whatever its configuration says.
    pub channels: usize,
}
impl Decoder {
    /// Forget all signal history but not the format of the stream.
    pub(super) fn restart(&mut self) {
        self.tracks.clear()
    }
    /// Every frame may depend on all earlier ones.
    pub(super) fn adaptive(&self) -> bool {
        self.enhanced
            || self
                .setup
                .as_ref()
                .is_some_and(|s| s.1.half || s.1.object != 2)
    }
    fn track(&mut self, kind: usize, tag: usize) -> &mut Track {
        let i = self
            .tracks
            .iter()
            .position(|t| (t.kind, t.tag) == (kind, tag))
            .unwrap_or_else(|| {
                self.tracks.push(Track {
                    kind,
                    tag,
                    ..Default::default()
                });
                self.tracks.len() - 1
            });
        &mut self.tracks[i]
    }
    /// One LATM packet including its LOAS header.
    pub fn latm(
        &mut self,
        b: &[u8],
        last: &mut Option<Latm>,
        out: &mut Vec<[f32; 2]>,
    ) -> Option<()> {
        let (layout, start) = Latm::read(b, *last)?;
        *last = Some(layout);
        let mut r = Bits::new(b);
        r.pos = start;
        for _ in 0..layout.blocks {
            let mut n = layout.fixed.unwrap_or(0);
            while layout.fixed.is_none() {
                let v = r.get(8)?;
                n += 8 * v;
                if v < 255 {
                    break;
                }
            }
            let data = piece(&mut r, n)?;
            self.packet(&data, layout.idx, layout.channels, out)?
        }
        Some(())
    }
    /// One ADTS frame including its header.
    pub fn adts(&mut self, b: &[u8], out: &mut Vec<[f32; 2]>) -> Option<()> {
        let (idx, nc, start, _) = header(b)?;
        let mut r = Bits::new(b);
        r.skip(start * 8)?;
        if self.setup.is_none() {
            let mut setup = Setup::plain(nc)?;
            setup.object = (b[2] >> 6) as usize + 1;
            self.setup = Some((nc, setup))
        }
        let n = blocks(b);
        for _ in 0..n {
            self.block(&mut r, idx, nc, out)?;
            r.pos = r.pos.next_multiple_of(8);
            if n > 1 && b[1] & 1 == 0 {
                r.skip(16)?
            }
        }
        Some(())
    }
    pub fn packet(
        &mut self,
        data: &[u8],
        idx: usize,
        nc: usize,
        out: &mut Vec<[f32; 2]>,
    ) -> Option<()> {
        self.block(&mut Bits::new(data), idx, nc, out)
    }
    /// Bytes of the packet that begins here, which only its end mark tells.
    pub fn extent(&mut self, data: &[u8], (idx, nc): (usize, usize)) -> Option<usize> {
        let mut r = Bits::new(data);
        self.block(&mut r, idx, nc, &mut vec![])?;
        let mut end = r.clone();
        end.pos = r.pos.checked_sub(3)?;
        let rest = r.pos.next_multiple_of(8) - r.pos;
        (end.get(3)? == 7 && r.get(rest)? == 0).then_some(r.pos / 8)
    }
    fn block(
        &mut self,
        r: &mut Bits,
        idx: usize,
        nc: usize,
        out: &mut Vec<[f32; 2]>,
    ) -> Option<()> {
        if idx >= 13 || out.len() + 1024 > LIMIT / 8 {
            return None;
        }
        if self.setup.as_ref().is_none_or(|s| s.0 != nc) {
            let setup = Setup::of(nc)?;
            self.enhanced = setup.replicated == Some(true) && !setup.half;
            self.basic = setup.replicated == Some(false);
            self.setup = Some((nc, setup));
            self.tracks.clear();
        }
        let setup = &mut self.setup.as_mut()?.1;
        let c = Context {
            idx,
            object: setup.object,
            frame: setup.frame,
        };
        let half = setup.half;
        // Make perceptual noise reproducible across seeks without storing RNG checkpoints.
        self.rng = r.data[r.pos / 8..]
            .iter()
            .fold(0x72154b7du32, |v, &b| v.rotate_left(5) ^ b as u32);
        let mut elements: Vec<Parsed> = vec![];
        let mut couplings: Vec<(usize, Coupling)> = vec![];
        loop {
            let id = match r.get(3) {
                Some(id) => id,
                // The end marker is sometimes missing.
                None if !elements.is_empty() => break,
                None => return None,
            };
            match id {
                SINGLE | PAIR | LOW => {
                    let tag = r.get(4)?;
                    let ch = self.element(r, c, id, tag)?;
                    if elements.len() >= 64 || elements.iter().any(|e| (e.kind, e.tag) == (id, tag))
                    {
                        return None;
                    }
                    elements.push(Parsed {
                        kind: id,
                        tag,
                        ch,
                        sbr: None,
                    })
                }
                COUPLING => {
                    let tag = r.get(4)?;
                    if couplings.len() >= 16 {
                        return None;
                    }
                    couplings.push((tag, Coupling::parse(r, c, &mut self.rng)?))
                }
                4 => {
                    // Data stream element.
                    r.skip(4)?;
                    let align = r.flag()?;
                    let mut n = r.get(8)?;
                    if n == 255 {
                        n += r.get(8)?
                    }
                    if align {
                        r.pos = r.pos.next_multiple_of(8)
                    }
                    r.skip(8 * n)?
                }
                5 => {
                    let places = program(r)?;
                    // Only the first program counts.
                    if elements.is_empty() {
                        self.setup.as_mut()?.1.places = places
                    }
                }
                6 => {
                    let mut n = r.get(4)?;
                    if n == 15 {
                        n = 14 + r.get(8)?
                    }
                    let end = r.pos + n * 8;
                    if end > r.end {
                        if elements.is_empty() {
                            return None;
                        }
                        break;
                    }
                    if n > 0
                        && c.frame == 1024
                        && !self.basic
                        && let Some(e) = elements.last_mut().filter(|e| e.kind < 2)
                    {
                        let ty = r.get(4)?;
                        if ty == 13 || ty == 14 {
                            if ty == 14 {
                                r.skip(10)?
                            }
                            let mut payload = r.clone();
                            payload.end = end;
                            self.enhanced |= !half;
                            let (kind, tag) = (e.kind, e.tag);
                            // Damaged data only loses the upper bands.
                            e.sbr = self.track(kind, tag).sbr.parse(
                                &mut payload,
                                2 * RATES[idx],
                                kind + 1,
                            )
                        }
                    }
                    r.pos = end;
                }
                _ => break,
            }
        }
        if elements.is_empty() {
            return None;
        }
        let count = |e: &Parsed| 1 + (e.kind == PAIR) as usize;
        self.channels = elements.iter().map(count).sum();
        self.basic |= !self.enhanced && !half;
        for (tag, k) in &mut couplings {
            let mut x = k.source.x;
            k.source.filter(&mut x, false);
            k.source.x = x;
            if k.point == 3 {
                k.signal = self.track(COUPLING, *tag).ch[0].render(&k.source, c)
            }
        }
        let weights = arrange(&self.setup.as_ref()?.1.places, &elements);
        let (enhanced, count) = (self.enhanced, elements.len());
        let start = out.len();
        out.resize(start + c.frame * if enhanced { 2 } else { 1 }, [0.; 2]);
        for (mut e, mut gain) in elements.into_iter().zip(weights) {
            let track = self.track(e.kind, e.tag);
            let mut pcm = vec![[0.; 2]; c.frame];
            for (i, ch) in e.ch.iter_mut().enumerate() {
                let state = &mut track.ch[i];
                let couple = |x: &mut [f64; 1024], point| {
                    for (_, k) in couplings.iter().filter(|k| k.1.point == point) {
                        k.spectrum(&k.lists(e.kind, e.tag, i), x)
                    }
                };
                couple(&mut ch.x, 0);
                state.long_term(ch, c.frame);
                let mut x = ch.x;
                ch.filter(&mut x, false);
                couple(&mut x, 1);
                ch.x = x;
                let mut y = state.render(ch, c);
                for (_, k) in couplings.iter().filter(|k| k.1.point == 3) {
                    for g in k.lists(e.kind, e.tag, i) {
                        for (y, v) in y.iter_mut().zip(&k.signal) {
                            *y += v * g[0] as f32
                        }
                    }
                }
                for (p, v) in pcm.iter_mut().zip(y) {
                    p[i] = v
                }
            }
            if enhanced || half {
                let single = e.kind == SINGLE && count == 1;
                let stereo;
                (pcm, stereo) = track.sbr.apply(e.sbr, &pcm, e.kind == PAIR, single, half);
                if stereo {
                    gain = [[1., 0.], [0., 1.]]
                }
            }
            for (o, p) in out[start..].iter_mut().zip(&pcm) {
                for side in 0..2 {
                    o[side] += p[0] * gain[0][side] + p[1] * gain[1][side]
                }
            }
        }
        Some(())
    }
    /// Spectra of a single channel or a channel pair element.
    fn element(&mut self, r: &mut Bits, c: Context, id: usize, tag: usize) -> Option<Vec<Channel>> {
        let mut mask = vec![];
        let mut common = None;
        let mut second = None;
        if id == PAIR && r.flag()? {
            let w = Windows::parse(r, c)?;
            // The second channel has prediction parameters of its own.
            if w.predicted && r.flag()? {
                second = Some(Ltp::parse(r, w.max)?)
            }
            let mode = r.get(2)?;
            if mode == 3 {
                return None;
            }
            for _ in 0..w.max * w.groups.len() {
                mask.push(mode == 2 || mode == 1 && r.flag()?)
            }
            common = Some(w)
        }
        let mut a = Channel::parse(r, c, common.as_ref(), &mut self.rng)?;
        if id != PAIR {
            self.track(id, tag).ch[0].predict(&mut a, c);
            return Some(vec![a]);
        }
        if let Some(w) = &mut common {
            w.ltp = second
        }
        let mut b = Channel::parse(r, c, common.as_ref(), &mut self.rng)?;
        if let Some(w) = &common {
            for (i, start, end) in w.bands() {
                if mask[i] && a.books[i] < 13 && b.books[i] < 13 {
                    for j in start..end {
                        let (x, y) = (a.x[j], b.x[j]);
                        a.x[j] = x + y;
                        b.x[j] = x - y
                    }
                }
            }
        }
        let [p, q] = &mut self.track(id, tag).ch;
        p.predict(&mut a, c);
        q.predict(&mut b, c);
        for (i, start, end) in b.w.bands() {
            if b.books[i] >= 14 {
                let flip = common.is_some() && mask[i];
                let gain = b.gain[i] * if (b.books[i] == 14) ^ flip { -1. } else { 1. };
                for j in start..end {
                    b.x[j] = a.x[j] * gain
                }
            }
        }
        Some(vec![a, b])
    }
}
/// Mixing gains of each element. Streams do not always hold the elements
/// which their configuration promises.
fn arrange(places: &[Place], elements: &[Parsed]) -> Vec<[[f32; 2]; 2]> {
    let kinds = |p: &[Element]| {
        p.len() == elements.len() && p.iter().zip(elements).all(|(p, e)| p.0 == e.kind)
    };
    let mut taken = vec![false; places.len()];
    let mut find = |e: &Parsed, exact: bool| {
        let i = places.iter().zip(&taken).position(|(p, &t)| {
            !t && p.kind == e.kind && (!exact || p.tag.is_none_or(|t| t == e.tag))
        })?;
        taken[i] = true;
        Some(places[i].weights)
    };
    let known: Option<Vec<_>> = elements
        .iter()
        .map(|e| find(e, true).or_else(|| find(e, false)))
        .collect();
    if let Some(v) = known {
        return v;
    }
    let guess = (1..=14).filter_map(standard).find(|p| kinds(p));
    let guess: Vec<Element> = match guess {
        Some(p) => p.to_vec(),
        // Two single channels are a stereo pair.
        None if elements.len() == 2 && elements.iter().all(|e| e.kind == SINGLE) => {
            vec![(SINGLE, [mix::FL, NO]), (SINGLE, [mix::FR, NO])]
        }
        None => elements
            .iter()
            .map(|e| (e.kind, [[FC, NO], FRONT, [NO, NO], SUB.1][e.kind]))
            .collect(),
    };
    self::places(&guess, &[])
        .into_iter()
        .map(|p| p.weights)
        .collect()
}
pub fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
    super::packets::decode(m, b)
}
// Escape values are allowed for the usual rates only.
fn rate_index(r: &mut Bits) -> Option<usize> {
    match r.get(4)? {
        15 => {
            let rate = r.get(24)?;
            RATES.iter().position(|&v| v == rate)
        }
        i => (i < 13).then_some(i),
    }
}
/// Size of a LATM packet with its LOAS header.
pub fn loas(b: &[u8]) -> Option<usize> {
    let h = b.get(..3)?;
    let n = (h[1] as usize & 31) << 8 | h[2] as usize;
    (h[0] == 0x56 && h[1] >> 5 == 7 && n > 1).then_some(n + 3)
}
/// Layout of LATM packets, ISO 14496-3 section 1.7. It is repeated now and
/// then, and the packets in between refer to it.
#[derive(Clone, Copy, PartialEq)]
pub struct Latm {
    pub idx: usize,
    pub channels: usize,
    /// Raw data blocks for each packet.
    pub blocks: usize,
    /// Size in bits if all blocks have the same.
    fixed: Option<usize>,
}
impl Latm {
    /// The layout in a packet, or `last` if the packet refers to it. Also
    /// returns the position of the first block.
    pub fn read(b: &[u8], last: Option<Self>) -> Option<(Self, usize)> {
        let mut r = Bits::new(b);
        r.skip(24)?;
        if r.flag()? {
            return Some((last?, r.pos));
        }
        let value = |r: &mut Bits| {
            let n = r.get(2)?;
            r.get(8 * (n + 1))
        };
        let version = r.flag()?;
        if version {
            // The second variant is reserved.
            if r.flag()? {
                return None;
            }
            value(&mut r)?;
        }
        // One program with one layer.
        r.skip(1)?;
        let blocks = r.get(6)? + 1;
        if r.get(7)? != 0 {
            return None;
        }
        let channels;
        let idx;
        if version {
            let n = value(&mut r)?;
            let data = piece(&mut r, n)?;
            (idx, channels) = config(&data)?
        } else {
            let start = r.pos;
            let n = (r.end - start).min(8 * 256);
            let data = piece(&mut r, n)?;
            let mut c = Bits::new(&data);
            (idx, channels) = parse(&mut c, false)?;
            r.pos = start + c.pos
        }
        let fixed = match r.get(3)? {
            0 => {
                r.skip(8)?;
                None
            }
            1 => Some((r.get(9)? + 20) * 8),
            _ => return None,
        };
        // Other data follows the blocks and is not needed.
        if r.flag()? {
            if version {
                value(&mut r)?;
            } else {
                while r.get(9)? > 255 {}
            }
        }
        if r.flag()? {
            r.skip(8)?
        }
        let layout = Self {
            idx,
            channels,
            blocks,
            fixed,
        };
        Some((layout, r.pos))
    }
}
/// Copy bits to the start of a byte.
fn piece(r: &mut Bits, mut n: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(n / 8 + 1);
    while n >= 8 {
        out.push(r.get(8)? as u8);
        n -= 8
    }
    if n > 0 {
        out.push((r.get(n)? << (8 - n)) as u8)
    }
    Some(out)
}
/// Speakers of a stream with these parameters.
pub fn speakers(channels: usize) -> usize {
    match channels & 15 {
        7 => 8,
        n => n,
    }
}
/// Rate index and stream parameters of an AudioSpecificConfig.
pub fn config(b: &[u8]) -> Option<(usize, usize)> {
    parse(&mut Bits::new(b), true)
}
fn parse(r: &mut Bits, extended: bool) -> Option<(usize, usize)> {
    let object = |r: &mut Bits| match r.get(5)? {
        31 => Some(32 + r.get(6)?),
        v => Some(v),
    };
    let mut kind = object(r)?;
    let idx = rate_index(r)?;
    let nc = r.get(4)?;
    let mut extension = None;
    let mut replicated = None;
    if matches!(kind, 5 | 29) {
        extension = Some(rate_index(r)?);
        replicated = Some(true);
        kind = object(r)?;
    }
    if !matches!(kind, 1 | 2 | 4) {
        return None;
    }
    let mut setup = Setup::plain(nc)?;
    setup.object = kind;
    if r.flag()? {
        setup.frame = 960
    }
    if r.flag()? {
        r.skip(14)?
    }
    r.skip(1)?;
    if nc == 0 {
        setup.places = program(r)?
    }
    // Backward compatible signalling after the core parameters.
    if extended
        && replicated.is_none()
        && r.get(11) == Some(0x2b7)
        && object(r) == Some(5)
        && let Some(present) = r.flag()
    {
        replicated = Some(present);
        if present {
            extension = Some(rate_index(r)?)
        }
    }
    if setup.frame == 960 {
        replicated = None
    }
    setup.replicated = replicated;
    if replicated == Some(true) {
        setup.half = extension == Some(idx)
    }
    Some((idx, setup.code(nc)?))
}
#[test]
fn configurations() {
    assert_eq!(config(&[0x12, 0x10]), Some((4, 2)));
    assert_eq!(config(&[0x11, 0xb0]), Some((3, 6)));
    // Explicit band replication over a 22050 Hz core.
    let (idx, code) = config(&[0x2b, 0x8a, 0x08, 0x00]).unwrap();
    assert_eq!((idx, code >= REGISTERED), (7, true));
    assert_eq!(Setup::of(code).unwrap().replicated, Some(true));
    assert_eq!(config(&[0x2b, 0x8a, 0x08, 0x00]), Some((idx, code)));
    // Scalable sampling rate.
    assert_eq!(config(&[0x1a, 0x10]), None);
    assert_eq!(config(&[0x12]), None);
}
