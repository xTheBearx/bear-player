//! Read residual grids and reconstruct each pair of frequency bands.
use super::*;

/// Stream order determines the quantizer, while the decoded band indexes
/// the sample buffers.
#[derive(Clone, Copy)]
struct Slot {
    index: usize,
    band: usize,
}

impl Pair {
    fn profile(&mut self, s: Setup, profile: usize) {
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
        self.quantizers = quantizers;
        for (q, from) in self.quantizers.iter_mut().zip(order) {
            *q = quantizers[from]
        }
    }
}

fn read_image(b: &mut Low, image: &mut [u8; 5], least: usize) {
    for v in &mut image[1..] {
        let code = b.code(IMAGE) as usize + least;
        let at = 16 + (code >> 1) as isize * if code & 1 > 0 { 1 } else { -1 };
        *v = if (0..34).contains(&at) { at as u8 } else { 16 }
    }
}

impl Express {
    /// Both grids of a pair of channels and its samples in two parts.
    pub(super) fn residual(&mut self, pair: usize, parts: [&[u8]; 4]) -> Option<()> {
        let s = self.setup;
        let p = Both::new(pair, s.channels);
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
        self.remaining_samples(&mut Low::new(two), p)
    }

    fn remaining_samples(&mut self, b: &mut Low, p: Both) -> Option<()> {
        let s = self.setup;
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
        self.averages(b, p);
        if b.left() < 0 {
            return None;
        }
        if p.a != p.b && !b.short(8) {
            self.images(b, p, (s.bands - s.mono).div_ceil(4));
        }
        Some(())
    }
    fn averages(&mut self, b: &mut Low, p: Both) {
        let s = self.setup;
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
    }

    fn images(&mut self, b: &mut Low, p: Both, groups: usize) {
        let least = [b.get(4), b.get(4)];
        let (left, right) = self.channels.split_at_mut(p.b);
        for (a, z) in left[p.a]
            .image
            .iter_mut()
            .zip(&mut right[0].image)
            .take(groups)
        {
            for (image, least) in [a, z].into_iter().zip(least) {
                read_image(b, image, least);
            }
        }
        self.pairs[p.pair].placed = b.left() >= 0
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
        for average in g.average.iter_mut().take(s.bands).skip(s.mono.max(4)) {
            if b.short(20) {
                break;
            }
            *average = (b.code(AVERAGE) - 16) as i8;
        }
        Some(())
    }
    /// Quantizers and all about the first two bands.
    fn high_grid(&mut self, b: &mut Low, p: Both) -> Option<()> {
        self.pairs[p.pair].profile(self.setup, b.get(8));
        self.predictors(b, p, 0..2);
        self.samples(b, p, 0..2, false)?;
        for i in [0, 1] {
            for channel in &mut self.channels[p.a..=p.b] {
                scales(b, &mut channel.grids.first[i])?;
            }
        }
        Some(())
    }
    /// The second grid has a scale for every other sample.
    fn second_grid(
        &mut self,
        b: &mut Low,
        p: Both,
        grid_parts: std::ops::Range<usize>,
        other: bool,
    ) {
        let s = self.setup;
        let end = grid_parts.end.min(part_of(&SECOND, s.bands - 1) + 1);
        for i in grid_parts.start..end {
            for c in p.a..=p.b {
                if (c != p.a && SECOND[i] >= s.mono) == other {
                    fine_scales(b, &mut self.channels[c].grids.second[i]);
                } else if !other {
                    let values = self.channels[p.a].grids.second[i];
                    self.channels[c].grids.second[i] = values;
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
            let Some(band) = self.index(b, i, other) else {
                break;
            };
            if band >= s.bands {
                return None;
            }
            let slot = Slot { index: i, band };
            self.update_grid(b, p, slot, other);
            if p.a != p.b && !self.flags(b, p, band, other) {
                break;
            }
            self.decode_channels(b, p, slot, other)?;
        }
        Some(())
    }
}

impl Express {
    fn decode_channels(
        &mut self,
        b: &mut Low,
        p: Both,
        Slot { index, band }: Slot,
        other: bool,
    ) -> Option<()> {
        let q = self.pairs[p.pair].quantizers[index];
        if q == 0 {
            return None;
        }
        let split = index < self.setup.pair && band >= self.setup.mono;
        if !split || !other {
            self.band(b, (p.a, band), q, false);
        }
        if p.a != p.b && (!split || other) {
            self.band(b, (p.b, band), q, split);
        }
        Some(())
    }

    fn index(&mut self, b: &mut Low, i: usize, other: bool) -> Option<usize> {
        if i < 6 {
            return Some(i);
        }
        if other && i < self.setup.pair {
            return Some(self.order[i] as usize);
        }
        if b.short(28) {
            return None;
        }
        let band = b.get(self.setup.limited + 3).max(6);
        self.order[i] = band as u8;
        Some(band)
    }

    fn update_grid(&mut self, b: &mut Low, p: Both, slot: Slot, other: bool) {
        let Slot { index: i, band } = slot;
        if i == 12 {
            for v in 4..self.setup.plain {
                self.third_grid(b, p, v, other)
            }
        } else if i < 12 && band >= 4 {
            self.third_grid(b, p, band, other)
        }
    }

    fn flags(&mut self, b: &mut Low, p: Both, band: usize, alt: bool) -> bool {
        if b.short(20) {
            return false;
        }
        let pair = &mut self.pairs[p.pair];
        if !alt || band >= self.setup.pair {
            pair.opposite[band] = b.get(8) as u8
        }
        if alt && band >= self.setup.mono {
            pair.exchanged[band] = b.get(8) as u8
        }
        true
    }

    pub(super) fn random(&mut self, scale: f32) -> f32 {
        self.random = self.random.wrapping_mul(1103515245).wrapping_add(12345);
        self.random as f32 * scale
    }
    /// The samples of one band, with noise in place of missing ones.
    fn band(
        &mut self,
        b: &mut Low,
        (channel, band): (usize, usize),
        quantizer: u8,
        whole_band: bool,
    ) {
        if b.short(20) {
            return;
        }
        let second = b.flag();
        let out = &mut self.channels[channel].times[band][PAST..];
        let n = quantized(b, quantizer, second, out);
        if whole_band && b.left() < 20 {
            return;
        }
        let scale = self.setup.noise(band);
        for i in n..TIMES {
            self.channels[channel].times[band][PAST + i] = self.random(scale)
        }
        self.channels[channel].grids.present |= 1 << band
    }
}

fn fine_scales(b: &mut Low, values: &mut [u8; 64]) {
    values.fill(0);
    for group in values.as_chunks_mut::<8>().0 {
        if b.left() < 1 {
            break;
        }
        if !b.flag() {
            continue;
        }
        for v in group {
            if b.short(20) {
                break;
            }
            *v = b.code(FINE) as u8;
        }
    }
}

/// A packed code may extend past the end of the band. Consume the whole
/// code but store only the samples that fit.
fn quantized(b: &mut Low, q: u8, second: bool, out: &mut [f32]) -> usize {
    let mut n = 0;
    let mut put = |v: f32| {
        if let Some(o) = out.get_mut(n) {
            *o = v;
            n += 1
        }
    };
    match q {
        2 if second => sparse_levels(b, put),
        4 => {
            for _ in 0..TIMES {
                if b.left() < 6 {
                    break;
                }
                put(LEVELS[b.code(LEVEL) as usize & 7])
            }
        }
        _ => packed_levels(b, q, put),
    }
    n
}

fn sparse_levels(b: &mut Low, mut put: impl FnMut(f32)) {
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

fn packed_levels(b: &mut Low, quantizer: u8, mut put: impl FnMut(f32)) {
    let left = b.left().max(0) as usize;
    match quantizer {
        1 => {
            for _ in 0..(left / 8).min(TIMES / 8) {
                let code = b.get(8);
                (0..8).for_each(|k| put([-0.47, 0.47][code >> k & 1]))
            }
        }
        2 => ternary(b, left, put),
        3 => {
            for _ in 0..(left / 7).min(TIMES.div_ceil(3)) {
                let code = Some(b.get(7)).filter(|&v| v < 125).unwrap_or(62);
                for d in [25, 5, 1] {
                    put([-0.875, -0.375, 0., 0.375, 0.875][code / d % 5])
                }
            }
        }
        _ => {
            for _ in 0..(left / 4).min(TIMES) {
                put(b.get(4) as f32 * 0.175 - 1.3125)
            }
        }
    }
}

fn ternary(b: &mut Low, left: usize, mut put: impl FnMut(f32)) {
    for _ in 0..(left / 8).min(TIMES.div_ceil(5)) {
        // Digits with the most significant first. Others are zero.
        let code = Some(b.get(8)).filter(|&v| v < 243).unwrap_or(121);
        for d in [81, 27, 9, 3, 1] {
            put([-0.645, 0., 0.645][code / d % 3])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_ternary_samples_consume_the_last_partial_group() {
        let mut data = [242; 27];
        data[0] = 243;
        let mut b = Low::new(&data);
        let mut out = [1.; TIMES];
        assert_eq!(quantized(&mut b, 2, false, &mut out), TIMES);
        assert_eq!(&out[..5], &[0.; 5]);
        assert_eq!(&out[5..], &[0.645_f32; TIMES - 5]);
        assert_eq!(b.left(), 8);
    }

    #[test]
    fn short_second_grid_zeros_unavailable_scales() {
        let mut b = Low::new(&[1, 0]);
        let mut scales = [42; 64];
        fine_scales(&mut b, &mut scales);
        assert_eq!(b.left(), 0);
        assert_eq!(scales, [0; 64]);
    }
}
