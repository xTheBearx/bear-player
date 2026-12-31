//! Read residual grids and reconstruct each pair of frequency bands.
use super::*;

impl Express {
    /// Both grids of a pair of channels and its samples in two parts.
    pub(super) fn residual(&mut self, pair: usize, parts: [&[u8]; 4]) -> Option<()> {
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
    pub(super) fn random(&mut self, scale: f32) -> f32 {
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
}
