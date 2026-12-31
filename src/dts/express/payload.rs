//! Decode low-bitrate frame setup, residual chunks and tonal groups.

use super::*;

fn low_step(wide: bool, size: i32) -> i32 {
    match (wide, size) {
        (true, ..16) => -8 + size / 2,
        (true, _) => size / 2 - 7,
        (false, ..4) => size - 4,
        (false, _) => 2 * size - 6,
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
        let body = self.body(data)?;
        self.begin();
        self.chunks(body);
        Some(self.filter())
    }

    fn body<'a>(&mut self, data: &'a [u8]) -> Option<&'a [u8]> {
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
        match id {
            // The other kind has no checksum.
            4 => body.get(2..),
            6 => Some(body),
            _ => None,
        }
    }

    fn chunks(&mut self, mut rest: &[u8]) {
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
        let scale = (16 << self.setup.range) as f32 * 7.826_589e-6;
        for v in &mut self.low {
            let code = b.get(bits + 1);
            let size = code & ((1 << bits) - 1);
            let delta = step * (2 * size + 1) as f32 / (1 << bits) as f32;
            let sign = if code >> bits > 0 { -delta } else { delta };
            value = (value + sign).clamp(-3., 3.);
            at += low_step(wide, size as i32);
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
            part += self.tone_part(b, group, bits, at)?;
        }
        Some(())
    }

    fn tone_part(&mut self, b: &mut Low, group: usize, bits: usize, at: usize) -> Option<usize> {
        let mut place = 1;
        loop {
            if b.left() < 1 {
                return None;
            }
            let code = b.code(GROUPS + group) as usize;
            let jump = *JUMPS.get(code)? as usize + b.get(code >> 2);
            if jump <= 1 {
                // One of the two ends skips eight parts.
                return Some(if jump == 1 { 8 } else { 1 });
            }
            place += jump - 2;
            if place >> (5 - group) > self.setup.bands * 4 - 6 {
                return None;
            }
            self.tone(b, place, group, bits);
            self.bounds[group][at].1 = self.head as u16;
            place += 1
        }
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
        let tone = Tone::new(place, group, &channels[..s.channels]);
        self.tones[self.head] = tone;
        self.head = (self.head + 1) % TONES
    }
}

impl Tone {
    fn new(place: usize, group: usize, channels: &[(i32, i32)]) -> Self {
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
        for (i, &(level, phase)) in channels.iter().enumerate() {
            tone.level[i] = if (0..LOUD as i32).contains(&level) {
                level as u8
            } else {
                0
            };
            tone.phase[i] = (128 - phase * 32) as u8;
            tone.phase[i] = tone.phase[i].wrapping_add(shift)
        }
        tone
    }
}
