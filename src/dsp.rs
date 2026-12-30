// Processing at the SDL output rate, of stereo sound or of all channels. Keep all filter history
// independent between channels and reset it on transport discontinuities.
mod ear;
pub use ear::{Ear, FLOOR};
pub const BANDS: [f32; 31] = [
    20., 25., 31.5, 40., 50., 63., 80., 100., 125., 160., 200., 250., 315., 400., 500., 630., 800.,
    1000., 1250., 1600., 2000., 2500., 3150., 4000., 5000., 6300., 8000., 10000., 12500., 16000.,
    20000.,
];
use bear_player::surround::Full;
type Pair = [f32; 2];
/// What plays at one moment. Without `wide` only the first two count.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Now {
    pub x: Full,
    pub wide: bool,
}
impl Now {
    #[cfg(test)]
    pub fn stereo(pair: Pair) -> Self {
        Self {
            x: bear_player::surround::front(pair),
            wide: false,
        }
    }
    fn used(&mut self) -> &mut [f32] {
        &mut self.x[..if self.wide { 8 } else { 2 }]
    }
    fn map(mut self, f: impl Fn(f32) -> f32) -> Self {
        self.used().iter_mut().for_each(|v| *v = f(*v));
        self
    }
    fn peak(&mut self) -> f32 {
        self.used().iter().fold(0., |a, v| a.max(v.abs()))
    }
    /// The stereo mix, as loud as the one of the decoders.
    fn pair(&self) -> Pair {
        let [l, r, c, _, bl, br, sl, sr] = self.x;
        if !self.wide {
            return [l, r];
        }
        let side = std::f32::consts::FRAC_1_SQRT_2;
        [(l, bl, sl), (r, br, sr)].map(|(a, b, s)| (a + side * (c + b + s)) / (1. + 2. * side))
    }
}
/// Speakers behind the listener that are not there play at the side.
pub fn fold(mut x: Full, channels: u8) -> Full {
    if channels < 8 {
        for i in [4, 5] {
            x[i + 2] += x[i] * std::f32::consts::FRAC_1_SQRT_2;
            x[i] = 0.
        }
    }
    x
}
#[derive(Clone, Copy)]
pub enum Control {
    /// Third octaves, or else octaves.
    Bands(bool),
    Gain(usize, i8),
    Bass(i8),
    Treble(i8),
    Level,
    Replay,
    /// Off, for a small range, or for the night.
    Dynamics(usize),
    Reset,
    Delay(i32),
    Spectrum,
}
#[derive(Default)]
struct Section {
    hz: f32,
    b: [f32; 3],
    a: [f32; 2],
    z: [Full; 2],
}
impl Section {
    fn peak(hz: f32, db: i8, q: f32, rate: f32) -> Self {
        let theta = std::f32::consts::TAU * hz.min(rate * 0.48) / rate;
        let gain = 10f32.powf(db as f32 / 40.);
        let alpha = theta.sin() / (2. * q);
        let middle = -2. * theta.cos();
        let norm = 1. + alpha / gain;
        Self {
            hz,
            b: [1. + alpha * gain, middle, 1. - alpha * gain].map(|v| v / norm),
            a: [middle / norm, (1. - alpha / gain) / norm],
            ..Self::default()
        }
    }
    /// What it does to a frequency, as a factor of the power.
    fn response(&self, hz: f32, rate: f32) -> f32 {
        let theta = std::f32::consts::TAU * hz.min(rate / 2.) / rate;
        let power = |v: [f32; 3]| {
            let across = v[0] + v[1] * theta.cos() + v[2] * (2. * theta).cos();
            let up = v[1] * theta.sin() + v[2] * (2. * theta).sin();
            across * across + up * up
        };
        power(self.b) / power([1., self.a[0], self.a[1]])
    }
    fn apply(&mut self, x: &mut [f32]) {
        let [z, y] = &mut self.z;
        for ((x, z), y) in x.iter_mut().zip(z).zip(y) {
            let v = self.b[0] * *x + *z;
            *z = self.b[1] * *x - self.a[0] * v + *y;
            *y = self.b[2] * *x - self.a[1] * v;
            *x = v
        }
    }
}
#[derive(Default)]
pub struct Sound {
    pub fine: bool,
    settings: [[i8; 31]; 2],
    pub bass: i8,
    pub treble: i8,
    sections: Vec<Section>,
    power: f32,
    gain: f32,
    peak: f32,
    pub level: bool,
    pub dynamics: usize,
    pub replay: bool,
    tag_gain: f32,
    pub delay: i32,
    pub spectrum: bool,
    buffer: Vec<f32>,
    pub bars: [f32; 31],
    /// Hears the sound before the filters.
    pub ear: Ear,
}
impl Sound {
    pub fn frequency(&self, i: usize) -> f32 {
        BANDS[if self.fine { i } else { 2 + 3 * i }]
    }
    pub fn bands(&self) -> usize {
        if self.fine { 31 } else { 10 }
    }
    pub fn band(&self, i: usize) -> i8 {
        self.settings[self.fine as usize][i]
    }
    /// What the filters add at a frequency, in dB.
    pub fn response(&self, hz: f32, rate: f32) -> f32 {
        let all = self.sections.iter().map(|s| s.response(hz, rate));
        10. * all.product::<f32>().max(1e-9).log10()
    }
    pub fn set_track(&mut self, db: f32) {
        self.tag_gain = 10f32.powf(db.clamp(-24., 24.) / 20.)
    }
    /// Take over the settings while the sound goes on.
    pub fn tune(&mut self, rate: f32) {
        let old = std::mem::take(&mut self.sections);
        for i in 0..self.bands() {
            let db = self.band(i);
            if db != 0 {
                self.sections.push(Section::peak(
                    self.frequency(i),
                    db,
                    if self.fine { 4.32 } else { 1.41 },
                    rate,
                ))
            }
        }
        for (f, db) in [(90., self.bass), (9000., self.treble)] {
            if db != 0 {
                self.sections.push(Section::peak(f, db, 0.55, rate))
            }
        }
        // A filter that was there before goes on from where it is.
        for s in &mut self.sections {
            if let Some(v) = old.iter().find(|v| v.hz == s.hz) {
                s.z = v.z
            }
        }
    }
    pub fn reset(&mut self, rate: f32) {
        self.sections.clear();
        self.tune(rate);
        self.gain = 1.;
        self.power = 0.;
        self.peak = 0.;
        self.buffer.clear();
        self.bars.fill(0.);
    }
    pub fn adjust(&mut self, c: Control) {
        use Control::*;
        match c {
            Bands(fine) => self.fine = fine,
            Gain(i, v) => self.settings[self.fine as usize][i] = v.clamp(-12, 12),
            Bass(v) => self.bass = v.clamp(-12, 12),
            Treble(v) => self.treble = v.clamp(-12, 12),
            Level => self.level = !self.level,
            Replay => self.replay = !self.replay,
            Dynamics(n) => self.dynamics = n % 3,
            Delay(v) => self.delay = v.clamp(-5000, 5000),
            Spectrum => self.spectrum = !self.spectrum,
            Reset => {
                let gain = self.tag_gain;
                *self = Self {
                    gain: 1.,
                    tag_gain: gain,
                    ear: std::mem::take(&mut self.ear),
                    ..Self::default()
                }
            }
        }
    }
    pub fn process(&mut self, mut x: Now, rate: f32) -> Now {
        if self.ear.on {
            self.ear.hear(x.pair(), rate)
        }
        for f in &mut self.sections {
            f.apply(x.used())
        }
        if self.replay && self.tag_gain > 0. {
            x = x.map(|v| v * self.tag_gain);
        }
        if self.level {
            let power = x.used().iter().map(|v| v * v).sum::<f32>() * 0.5;
            self.power += (power - self.power) * (2. / rate);
            if self.power > 0.00001 {
                let target = (0.125 / self.power.sqrt()).clamp(0.2, 4.);
                self.gain +=
                    (target - self.gain) * (if target < self.gain { 15. } else { 0.6 } / rate);
            }
            x = x.map(|v| v * self.gain);
        }
        if self.dynamics != 0 {
            let p = x.peak();
            self.peak += (p - self.peak) * (if p > self.peak { 400. } else { 7. } / rate);
            let (threshold, ratio, makeup) = if self.dynamics == 1 {
                (0.35, 0.67, 1.25)
            } else {
                (0.09, 0.87, 1.9)
            };
            let g = makeup * (threshold / self.peak.max(threshold)).powf(ratio);
            x = x.map(|v| v * g);
        }
        if self.spectrum {
            let [l, r] = x.pair();
            self.buffer.push((l + r) * 0.5);
            if self.buffer.len() == 2048 {
                for (i, v) in self.buffer.iter_mut().enumerate() {
                    *v *= 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / 2048.).cos();
                }
                for (i, &freq) in BANDS.iter().enumerate() {
                    let k = 2. * (std::f32::consts::TAU * freq / rate).cos();
                    let (mut a, mut b) = (0., 0.);
                    for &value in &self.buffer {
                        let c = value + k * a - b;
                        b = a;
                        a = c;
                    }
                    let power = (a * a + b * b - k * a * b).max(0.);
                    self.bars[i] = (self.bars[i] * 0.76)
                        .max((1. + (power / 262144.).max(1e-6).log10() / 6.).clamp(0., 1.));
                }
                self.buffer.clear();
            }
        }
        x
    }
}
/// Sound that is louder than in the file. What would be cut off at the loudest
/// possible level is held back smoothly instead.
#[derive(Default)]
pub struct Boost {
    peak: f32,
    /// Samples for which the peak still counts in full.
    hold: u32,
}
impl Boost {
    pub fn apply(&mut self, x: Now, volume: f32, rate: f32) -> Now {
        let mut x = x.map(|v| if v.is_finite() { v * volume } else { 0. });
        if volume <= 1. && !x.wide {
            self.peak = 0.
        } else {
            // It follows a peak at once, stays until the next one of a low tone
            // and then lets go within a fifth of a second.
            let now = x.peak();
            if now >= self.peak {
                self.peak = now;
                self.hold = (rate / 50.) as u32
            } else if self.hold > 0 {
                self.hold -= 1
            } else {
                self.peak = now.max(self.peak * (1. - 5. / rate))
            }
        }
        x.map(|v| (v / self.peak.max(1.)).clamp(-1., 1.))
    }
}
#[test]
fn boost_does_not_cut_off() {
    let wave = |i: usize, hz: f64| (i as f64 * hz * std::f64::consts::TAU / 48000.).sin() as f32;
    // Soft sound becomes louder by exactly that much.
    let mut boost = Boost::default();
    for i in 0..48000 {
        let x = wave(i, 440.) * 0.6;
        let y = boost.apply(Now::stereo([x; 2]), 1.5, 48000.);
        assert!((y.x[0] - x * 1.5).abs() < 1e-6)
    }
    // Up to 100 % nothing changes.
    let x = Now::stereo([0.9, -0.3]);
    assert_eq!(boost.apply(x, 1., 48000.), x);
    // A loud tone keeps its shape.
    for hz in [40., 440., 5000.] {
        let mut boost = Boost::default();
        for i in 0..96000 {
            let y = boost.apply(Now::stereo([wave(i, hz); 2]), 1.5, 48000.).x[0];
            assert!(y.abs() <= 1.);
            assert!(i < 4800 || (y - wave(i, hz)).abs() < 0.005, "{hz} {i}")
        }
    }
}
/// Give each speaker its part. Stereo sound also reaches those around the
/// listener if `spread` says so.
pub fn route(now: Now, n: u8, spread: bool, data: &mut Vec<f32>) {
    let [l, r, c, low, bl, br, sl, sr] = now.x;
    if n > 2 && (now.wide || !spread) {
        match n {
            6 => data.extend([l, r, c, low, sl, sr]),
            8 => data.extend([l, r, c, low, bl, br, sl, sr]),
            _ => data.extend((0..n as usize).map(|i| now.x.get(i).copied().unwrap_or(0.))),
        }
        return;
    }
    let mid = (l + r) * 0.5;
    let side = (l - r) * 0.5;
    match n {
        1 => data.push(mid),
        6 => data.extend([l, r, mid, 0., side, -side]),
        8 => data.extend([l, r, mid, 0., side, -side, l * 0.5, r * 0.5]),
        _ => data.extend([l, r]),
    }
}
#[test]
fn audio_modes() {
    let mut dsp = Sound::default();
    dsp.adjust(Control::Bands(true));
    dsp.adjust(Control::Gain(17, 6));
    dsp.adjust(Control::Spectrum);
    dsp.reset(48000.);
    let mut peak = 0f32;
    for i in 0..4800 {
        let x = (std::f32::consts::TAU * 1000. * i as f32 / 48000.).sin() * 0.2;
        let y = dsp.process(Now::stereo([x, x]), 48000.);
        peak = peak.max(y.x[0]);
    }
    assert!((peak - 0.4).abs() < 0.02);
    assert!(dsp.bars[17] > dsp.bars[5]);
    for n in [1, 2, 6, 8] {
        let mut data = vec![];
        route(Now::stereo([1., -1.]), n, true, &mut data);
        assert_eq!(data.len(), n as usize);
        assert!(n < 6 || data[n as usize - 1] != 0.);
        data.clear();
        route(Now::stereo([1., -1.]), n, false, &mut data);
        assert_eq!(data.len(), n as usize);
        assert!(data.iter().skip(2).all(|v| *v == 0.));
    }
    dsp.adjust(Control::Reset);
    dsp.adjust(Control::Level);
    dsp.adjust(Control::Dynamics(2));
    dsp.reset(48000.);
    let mut y = 0.;
    for _ in 0..48000 {
        y = dsp.process(Now::stereo([1.; 2]), 48000.).x[0];
    }
    assert!(y > 0. && y < 0.4);
}
#[test]
fn every_channel_keeps_its_place() {
    let x = Now {
        x: std::array::from_fn(|i| (i + 1) as f32 / 10.),
        wide: true,
    };
    let play = |channels: u8| {
        let mut data = vec![];
        let x = Now {
            x: fold(x.x, channels),
            wide: true,
        };
        let x = Boost::default().apply(Sound::default().process(x, 48000.), 1., 48000.);
        route(x, channels, true, &mut data);
        data
    };
    assert_eq!(play(8), x.x);
    let six = play(6);
    // What is louder than possible is held back in all of them alike.
    let scale = six[0] / x.x[0];
    let side = |i: usize| (x.x[i + 2] + x.x[i] * std::f32::consts::FRAC_1_SQRT_2) * scale;
    let want = [0.1, 0.2, 0.3, 0.4].map(|v| v * scale);
    assert!((six[5] - 1.).abs() < 1e-6 && (six[4] - side(4)).abs() < 1e-6);
    assert!(six.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6));
    // Filters work on each channel by itself.
    let mut dsp = Sound::default();
    dsp.adjust(Control::Bass(6));
    dsp.reset(48000.);
    let mut y = x;
    for _ in 0..48000 {
        y = dsp.process(x, 48000.)
    }
    assert!(y.x.iter().zip(x.x).all(|(a, b)| (a - b).abs() < 0.01));
}
#[test]
fn tuning_leaves_no_gap() {
    let mut dsp = Sound::default();
    dsp.adjust(Control::Bass(6));
    dsp.reset(48000.);
    let mut last = 0f32;
    let mut step = 0f32;
    for i in 0..48000 {
        if i % 4800 == 0 {
            dsp.adjust(Control::Bass(6 - (i / 4800) as i8));
            dsp.tune(48000.)
        }
        let x = (std::f32::consts::TAU * 90. * i as f32 / 48000.).sin() * 0.2;
        let y = dsp.process(Now::stereo([x, x]), 48000.).x[0];
        step = step.max((y - last).abs());
        last = y
    }
    // As steep as the loudest wave itself, and no more.
    assert!(
        step < 0.4 * std::f32::consts::TAU * 90. / 48000. * 1.5,
        "{step}"
    );
}
#[test]
fn response_is_what_the_filters_do() {
    let mut dsp = Sound::default();
    dsp.adjust(Control::Bands(true));
    for (i, v) in [(10, 9), (11, 6), (17, -8), (25, 12)] {
        dsp.adjust(Control::Gain(i, v))
    }
    dsp.adjust(Control::Bass(-5));
    dsp.adjust(Control::Treble(4));
    for hz in [60., 200., 230., 900., 1000., 6300., 15000.] {
        dsp.reset(48000.);
        let (mut before, mut after) = (0., 0.);
        for i in 0..96000 {
            let x = (std::f32::consts::TAU * (hz * i as f32 / 48000.).fract()).sin() * 0.1;
            let y = dsp.process(Now::stereo([x, x]), 48000.).x[0];
            if i >= 48000 {
                before += (x * x) as f64;
                after += (y * y) as f64
            }
        }
        let real = 10. * (after / before).log10() as f32;
        let said = dsp.response(hz, 48000.);
        assert!((real - said).abs() < 0.1, "{hz} {real} {said}");
    }
}
// Read a bounded prefix of tagged audio. Handle UTF-8 FLAC/Vorbis comments
// and ID3 user-text frames in Latin-1, UTF-8 and ASCII-range UTF-16.
pub fn replay_db(path: &std::path::Path) -> Option<f32> {
    use std::io::Read;
    let mut f = bear_player::system::MediaFile::open(path).ok()?;
    let mut head = [0u8; 10];
    f.read_exact(&mut head).ok()?;
    let limit = if head.starts_with(b"ID3") {
        head[6..]
            .iter()
            .try_fold(0usize, |n, &b| (b < 128).then_some(n * 128 + b as usize))?
    } else if head.starts_with(b"fLaC") || head.starts_with(b"OggS") {
        1 << 20
    } else {
        return None;
    };
    let mut bytes = head.to_vec();
    f.take(limit.min(1 << 20) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    parse_gain(&bytes)
}
fn parse_gain(bytes: &[u8]) -> Option<f32> {
    let field = b"replaygain_track_gain";
    let flat: Vec<u8> = bytes
        .iter()
        .copied()
        .filter(|v| !matches!(*v, 0 | 254 | 255))
        .map(|v| v.to_ascii_lowercase())
        .collect();
    let pos = flat.windows(field.len()).position(|w| w == field)? + field.len();
    let tail = &flat[pos..];
    let i = tail.iter().position(|v| !matches!(*v, b' ' | b'='))?;
    let end = tail[i..]
        .iter()
        .take_while(|v| matches!(**v, b'+' | b'-' | b'.' | b'0'..=b'9'))
        .count();
    let db = std::str::from_utf8(&tail[i..i + end])
        .ok()?
        .parse::<f32>()
        .ok()?;
    db.is_finite().then_some(db)
}
#[test]
fn gain_fields() {
    assert_eq!(parse_gain(b"REPLAYGAIN_TRACK_GAIN=-7.35 dB"), Some(-7.35));
    assert_eq!(parse_gain(b"replaygain_track_gain\0+3.2 dB"), Some(3.2));
}

// Waveform similarity overlap-add. Anchor each output hop to the transport
// clock, search a small neighborhood for the best phase match, then blend
// adjacent grains. Source-rate conversion stays independent of playback speed.
#[derive(Default)]
pub struct Stretch {
    tail: Vec<Full>,
    grain: Vec<Full>,
    offset: usize,
}
impl Stretch {
    pub fn next(
        &mut self,
        time: f64,
        speed: f64,
        rate: u32,
        output: u32,
        source: impl Fn(usize) -> Option<Full>,
    ) -> Option<Full> {
        let center = time * rate as f64;
        let read = |pos: f64| -> Option<Full> {
            if pos < 0. {
                return None;
            }
            let i = pos as usize;
            let a = source(i)?;
            let b = source(i + 1).unwrap_or(a);
            let t = pos.fract() as f32;
            Some(std::array::from_fn(|k| a[k] + t * (b[k] - a[k])))
        };
        if speed == 1. {
            return read(center);
        }
        if self.offset >= self.grain.len() {
            let ratio = rate as f64 / output as f64;
            let hop = (output as usize / 80).max(1);
            let mut best = center;
            let mut min = f32::INFINITY;
            if self.tail.len() == hop {
                let radius = (output / 200) as i32;
                for delta in (-radius..=radius).step_by(2) {
                    let start = center + delta as f64 * ratio;
                    if start < 0. || read(start + ratio * (hop - 1) as f64).is_none() {
                        continue;
                    }
                    let mut err = 0.;
                    for i in (0..hop).step_by(8) {
                        let Some(x) = read(start + i as f64 * ratio) else {
                            err = f32::INFINITY;
                            break;
                        };
                        // Speech stands in the third channel.
                        for (x, old) in x[..3].iter().zip(self.tail[i]) {
                            err += (x - old).powi(2)
                        }
                        if err > min {
                            break;
                        }
                    }
                    // A slight preference for the nominal start avoids drift in silence.
                    err += delta.unsigned_abs() as f32 * 1e-8;
                    if err < min {
                        best = start;
                        min = err;
                    }
                }
            }
            read(center)?;
            self.grain.clear();
            self.offset = 0;
            for i in 0..hop {
                let Some(mut x) = read(best + i as f64 * ratio) else {
                    break;
                };
                if let Some(old) = self.tail.get(i) {
                    let t = (i + 1) as f32 / self.tail.len() as f32;
                    for k in 0..x.len() {
                        x[k] = old[k] + t * (x[k] - old[k]);
                    }
                }
                self.grain.push(x)
            }
            self.tail.clear();
            for i in self.grain.len()..self.grain.len() + hop {
                let Some(x) = read(best + i as f64 * ratio) else {
                    break;
                };
                self.tail.push(x)
            }
        }
        let x = *self.grain.get(self.offset)?;
        self.offset += 1;
        Some(x)
    }
}
#[test]
fn pitch_at_different_speeds() {
    for speed in [0.25, 0.5, 1., 1.5, 2., 3.] {
        let mut synth = Stretch::default();
        let mut prev = 0.;
        let mut rises = 0;
        for i in 0..24000 {
            let x = synth
                .next(i as f64 * speed / 48000., speed, 44100, 48000, |j| {
                    Some([(j as f64 * std::f64::consts::TAU * 440. / 44100.).sin() as f32; 8])
                })
                .unwrap()[0];
            if prev < 0. && x >= 0. {
                rises += 1
            }
            prev = x;
        }
        assert!((218..=221).contains(&rises), "{speed}x {rises}");
    }
}
