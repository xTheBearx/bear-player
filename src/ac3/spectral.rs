// ETSI TS 102 366 E.1.2.4 and E.2.6. State is shared by the blocks
// of one syncframe, never by different substreams.
use super::{Bits, Channel};

#[derive(Default)]
struct Envelope {
    attenuation: Option<usize>,
    active: bool,
    gains: Vec<(f64, f64)>,
}
#[derive(Default)]
pub(super) struct Extension {
    copy: usize,
    pub start: usize,
    bands: Vec<usize>,
    joined: [bool; 17],
    channels: [Envelope; 5],
}

impl Extension {
    pub fn attenuations(&mut self, b: &mut Bits, n: usize) -> Option<()> {
        for c in &mut self.channels[..n] {
            if b.flag()? {
                c.attenuation = Some(1 + b.get(5)?)
            }
        }
        Some(())
    }
    pub fn uses(&self, j: usize) -> bool {
        self.channels[j].active
    }
    pub fn read(&mut self, b: &mut Bits, first: bool, n: usize) -> Option<()> {
        if first {
            for i in (8..17).step_by(2) {
                self.joined[i] = true
            }
        }
        if first || b.flag()? {
            self.strategy(b, n)?;
        }
        if self.start == 0 {
            return Some(());
        }
        self.envelopes(b, n)
    }
    fn envelopes(&mut self, b: &mut Bits, n: usize) -> Option<()> {
        let end = *self.bands.last()? as f64;
        for c in &mut self.channels[..n] {
            if !c.active {
                continue;
            }
            if c.gains.is_empty() || b.flag()? {
                c.read(b, &self.bands, end)?;
            }
            if c.gains.len() + 1 != self.bands.len() {
                return None;
            }
        }
        Some(())
    }
    fn strategy(&mut self, b: &mut Bits, n: usize) -> Option<()> {
        self.bands.clear();
        if !b.flag()? {
            self.start = 0;
            for c in &mut self.channels {
                c.active = false;
                c.gains.clear()
            }
            return Some(());
        }
        for c in &mut self.channels[..n] {
            c.active = n == 1 || b.flag()?;
            if !c.active {
                c.gains.clear()
            }
        }
        self.layout(b)
    }
    fn layout(&mut self, b: &mut Bits) -> Option<()> {
        self.copy = 25 + 12 * b.get(2)?;
        let lo = b.get(3)?;
        let hi = b.get(3)?;
        let lo = if lo < 6 { lo + 2 } else { lo * 2 - 3 };
        let hi = if hi < 3 { hi + 5 } else { hi * 2 + 3 };
        self.start = 25 + 12 * lo;
        if hi <= lo || self.copy >= self.start {
            return None;
        }
        let custom = b.flag()?;
        self.bands.push(self.start);
        for i in lo + 1..hi {
            if custom {
                self.joined[i] = b.flag()?
            }
            if !self.joined[i] {
                self.bands.push(25 + 12 * i)
            }
        }
        self.bands.push(25 + 12 * hi);
        Some(())
    }
    pub fn apply(&self, channels: &mut [Channel], seed: &mut u32) {
        for (c, ch) in self.channels.iter().zip(channels) {
            if !c.active {
                continue;
            }
            let data = &mut ch.coeff;
            let (rms, wraps) = self.copy_bands(data);
            if let Some(code) = c.attenuation {
                self.attenuate(data, code, &wraps, c.gains.len());
            }
            for (i, w) in self.bands.windows(2).enumerate() {
                let (tone, random) = c.gains[i];
                for v in &mut data[w[0]..w[1]] {
                    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    let noise = *seed as i32 as f64 * (3f64.sqrt() / 2147483648.);
                    *v = *v * tone + noise * random * rms[i]
                }
            }
        }
    }
}

impl Extension {
    fn copy_bands(&self, data: &mut [f64; 256]) -> ([f64; 17], [bool; 17]) {
        let mut src = self.copy;
        let mut rms = [0.; 17];
        let mut wraps = [false; 17];
        for (i, w) in self.bands.windows(2).enumerate() {
            let size = w[1] - w[0];
            if src + size > self.start {
                src = self.copy;
                wraps[i] = true
            }
            let mut power = 0.;
            for dst in w[0]..w[1] {
                if src == self.start {
                    src = self.copy
                }
                data[dst] = data[src];
                power += data[dst] * data[dst];
                src += 1;
            }
            rms[i] = (power / size as f64).sqrt();
        }
        (rms, wraps)
    }
    // Filter the five bins around the first insertion and each
    // source wrap after measuring the unfiltered band power.
    fn attenuate(&self, data: &mut [f64; 256], code: usize, wraps: &[bool; 17], count: usize) {
        for (i, &edge) in self.bands[..count].iter().enumerate() {
            if i == 0 || wraps[i] {
                for (v, k) in data[edge - 2..edge + 3].iter_mut().zip([1, 2, 3, 2, 1]) {
                    *v *= 2f64.powf(-((code * k) as f64) / 15.)
                }
            }
        }
    }
}
impl Envelope {
    fn read(&mut self, b: &mut Bits, bands: &[usize], end: f64) -> Option<()> {
        let bias = b.get(5)? as f64 / 32.;
        let scale = 3 * b.get(2)? as i32;
        self.gains.clear();
        for band in bands.windows(2) {
            let exp = b.get(4)? as i32;
            let mant = b.get(2)? as f64;
            let coord = if exp == 15 {
                mant / 4.
            } else {
                (mant + 4.) / 8.
            };
            let gain = coord * 2f64.powi(5 - exp - scale);
            let noise = ((band[0] + band[1]) as f64 / (2. * end) - bias).clamp(0., 1.);
            self.gains
                .push((gain * (1. - noise).sqrt(), gain * noise.sqrt()));
        }
        Some(())
    }
}
