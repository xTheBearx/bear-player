//! Speaker routing and standard or enhanced coupling for one audio block.
use super::{Bits, Decoder, Frame, mix};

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

impl Frame {
    fn speaker(d: &mut Decoder, slot: &mut mix::Gains, speaker: mix::Speaker, mono: bool) {
        *slot = if mono { mix::BOTH } else { mix::gains(speaker) };
        for (sum, v) in d.level.iter_mut().zip(*slot) {
            *sum += v;
        }
    }

    // ETSI TS 102 366 E.1.3.1.8, most significant channel first. A
    // dependent channel replaces the same speaker in the core program.
    pub(super) fn route(&mut self, map: Option<u16>, d: &mut Decoder) -> Option<()> {
        let mask = map.unwrap_or(
            [
                0xa000, 0x4000, 0xa000, 0xe000, 0xa100, 0xe100, 0xb800, 0xf800,
            ][self.mode]
                | u16::from(self.lfe),
        );
        let mut j = 0;
        for (bit, speakers) in SPEAKERS.iter().enumerate() {
            let loc = 0x8000 >> bit;
            if mask & loc == 0 {
                continue;
            }
            let pair = matches!(bit, 5 | 6 | 9 | 10 | 11 | 13);
            for &speaker in speakers.iter().take(1 + usize::from(pair)) {
                let slot = self.weights.get_mut(j)?;
                if d.suppress & loc == 0 {
                    let mono = self.n == 1 && map.is_none() && bit == 1;
                    Self::speaker(d, slot, speaker, mono);
                }
                j += 1;
            }
        }
        d.locations = mask;
        (j == self.n + usize::from(self.lfe)).then_some(())
    }

    pub(super) fn coupling(&mut self, b: &mut Bits) -> Option<()> {
        let e = &mut self.e;
        if if e.active {
            e.change[e.block]
        } else {
            b.flag()?
        } {
            self.strategy(b)?;
        }
        if self.e.enhanced_coupling {
            self.enhanced_coordinates(b)
        } else if !self.bands.is_empty() {
            self.coordinates(b)
        } else {
            Some(())
        }
    }
    fn strategy(&mut self, b: &mut Bits) -> Option<()> {
        let e = &mut self.e;
        self.bands.clear();
        self.join.fill(false);
        if if e.active {
            e.coupled[e.block]
        } else {
            b.flag()?
        } {
            e.enhanced_coupling = e.active && b.flag()?;
            for j in 0..self.n {
                self.join[j] = e.active && self.mode == 2 || b.flag()?
            }
            if e.enhanced_coupling {
                self.enhanced_bands(b)?;
            } else {
                self.standard_bands(b)?;
            }
        } else {
            e.coordinates.fill(false);
            e.enhanced_coupling = false;
            e.leak = false;
            self.phase = false;
        }
        Some(())
    }
    fn enhanced_start(code: usize) -> usize {
        match code {
            0..=2 => 2 * code,
            3..=12 => code + 2,
            _ => code * 2 - 10,
        }
    }
    fn enhanced_bands(&mut self, b: &mut Bits) -> Option<()> {
        let e = &mut self.e;
        self.phase = false;
        // ETSI E.2.5. The first four sub-bands have six bins.
        let bin = |k: usize| if k < 4 { 13 + 6 * k } else { 37 + 12 * (k - 4) };
        let lo = Self::enhanced_start(b.get(4)?);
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
        for (k, joined) in e.ecpl_joined.iter_mut().enumerate().take(end).skip(lo + 1) {
            if k >= 9 && explicit {
                *joined = b.flag()?
            }
            if !*joined {
                self.bands.push(bin(k))
            }
        }
        Some(())
    }
    fn standard_bands(&mut self, b: &mut Bits) -> Option<()> {
        let e = &self.e;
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
        Some(())
    }
    fn enhanced_coordinates(&mut self, b: &mut Bits) -> Option<()> {
        let e = &mut self.e;
        b.skip(1)?;
        let first = self.join.iter().position(|&v| v)?;
        for j in 0..self.n {
            if !self.join[j] {
                e.coordinates[j] = false;
                continue;
            }
            let update = !e.coordinates[j] || b.flag()?;
            let reserved = j != first && (!e.coordinates[j] || b.flag()?);
            e.coordinates[j] = true;
            if update {
                Self::octaves(b, &mut self.coords[j][..self.bands.len()])?;
            }
            if reserved {
                b.skip(9 * (self.bands.len() - 1))?
            }
            if j != first {
                b.skip(1)?
            }
        }
        Some(())
    }
    fn octaves(b: &mut Bits, coords: &mut [f64]) -> Option<()> {
        for gain in coords {
            // Table E.2.10 represents four mantissas per octave.
            let v = b.get(5)?;
            *gain = if v == 31 {
                0.
            } else {
                [32., 27., 23., 19.][v % 4] * 2f64.powi(-5 - (v / 4) as i32)
            };
        }
        Some(())
    }
    fn coordinates(&mut self, b: &mut Bits) -> Option<()> {
        let e = &mut self.e;
        let mut changed = false;
        for j in 0..self.n {
            if !self.join[j] {
                e.coordinates[j] = false;
                continue;
            }
            if (e.active && !e.coordinates[j]) || b.flag()? {
                e.coordinates[j] = true;
                changed = true;
                Self::gains(b, &mut self.coords[j][..self.bands.len()])?;
            }
        }
        if self.phase && changed {
            for k in 0..self.bands.len() {
                self.coords[1][k] = self.coords[1][k].abs() * if b.flag()? { -1. } else { 1. }
            }
        }
        Some(())
    }
    fn gains(b: &mut Bits, coords: &mut [f64]) -> Option<()> {
        let master = b.get(2)? * 3;
        for gain in coords {
            let e = b.get(4)?;
            let v = b.get(4)?;
            *gain = (if e == 15 {
                v as f64 / 8.
            } else {
                1. + v as f64 / 16.
            }) * 2f64.powi(2 - (master + e) as i32);
        }
        Some(())
    }
}
