//! Apply the envelope and prediction, then synthesize PCM channel samples.
use super::*;

/// One 16-sample block of a stereo pair.
enum Stereo {
    Direct,
    MiddleSide,
    Duplicate { invert: bool },
    Exchange { invert: bool },
}

impl Pair {
    fn layout(&self, band: usize, part: usize, present: bool, mono: usize) -> Stereo {
        let opposite = self.opposite[band] >> part & 1 > 0;
        let exchanged = self.exchanged[band] >> part & 1 > 0;
        if band < mono {
            if opposite && present {
                Stereo::MiddleSide
            } else {
                Stereo::Direct
            }
        } else if !present {
            Stereo::Duplicate {
                invert: opposite && self.placed,
            }
        } else if exchanged {
            Stereo::Exchange { invert: opposite }
        } else {
            Stereo::Direct
        }
    }
}

impl Stereo {
    fn apply(&self, a: &mut [f32], b: &mut [f32]) {
        for (a, b) in a.iter_mut().zip(b) {
            let (x, y) = (*a, *b);
            match *self {
                Self::Direct => (),
                Self::MiddleSide => (*a, *b) = ((x + y) * 0.5, (x - y) * 0.5),
                Self::Duplicate { invert } => *b = if invert { -x } else { x },
                Self::Exchange { invert } => (*a, *b) = (y, if invert { -x } else { x }),
            }
        }
    }
}

impl Express {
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
                let range = PAST + 16 * part..PAST + 16 * part + 16;
                let (a, b) = (&mut a.times[band][range.clone()], &mut b.times[band][range]);
                let layout = pair.layout(band, part, present, s.mono);
                layout.apply(a, b);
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
        for c in &mut self.channels[p.a..=p.b] {
            for band in (s.mono..s.bands).filter(|&i| present >> i & 1 == 0) {
                let image = c.image[(band - s.mono) / 4].map(|v| TABLES.images[v as usize]);
                for (i, v) in c.times[band][PAST..].iter_mut().enumerate() {
                    let (k, i) = (i / 32, (i % 32) as f32);
                    *v *= (32. - i) * image[k] + i * image[k + 1]
                }
            }
        }
    }
    pub(super) fn filter(&mut self) -> Sound {
        let s = self.setup;
        let mut list = vec![];
        for pair in 0..s.channels.div_ceil(2) {
            self.filter_pair(Both::new(pair, s.channels));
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
    fn filter_pair(&mut self, p: Both) {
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
        if p.a != p.b && self.pairs[p.pair].placed {
            self.place(p)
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
            self.overlap(channel, &turned[..n], &mut out);
        }
        for t in &mut self.channels[channel].times[..s.bands] {
            t.copy_within(TIMES.., 0)
        }
        out
    }
    fn overlap(&mut self, channel: usize, turned: &[f32], out: &mut Vec<i32>) {
        let n = turned.len();
        let s = self.setup;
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
    /// Tones rise in one part of time and fall in the next.
    fn add_tones(&mut self, channel: usize, part: usize, lines: &mut [f32]) {
        // The residual is late by 22 parts.
        let part = part as isize - 22;
        for group in 0..5 {
            let at = ((self.frame << group) as isize + (part >> (5 - group))) as usize;
            let step = ((part & 31) as usize) << group & 31;
            let step = step + (1 << group) - 1;
            if let Some(fall) = 30usize.checked_sub(step) {
                let bounds = self.bounds[group][at.wrapping_sub(1) & 31];
                self.add_group(channel, bounds, fall, lines)
            }
            self.add_group(channel, self.bounds[group][at & 31], step, lines)
        }
    }
    fn add_group(&mut self, c: usize, (from, to): (u16, u16), step: usize, lines: &mut [f32]) {
        let t = &*TABLES;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_stereo_uses_each_parts_own_phase_and_exchange_flags() {
        let mut pair = Pair {
            placed: true,
            ..Pair::default()
        };
        pair.opposite[0] = 1;
        pair.opposite[1] = 3;
        pair.exchanged[1] = 1;
        let check = |band, part, present| {
            let (mut a, mut b) = ([4.], [2.]);
            pair.layout(band, part, present, 1).apply(&mut a, &mut b);
            (a[0], b[0])
        };
        assert_eq!(check(0, 0, true), (3., 1.));
        assert_eq!(check(0, 1, true), (4., 2.));
        assert_eq!(check(1, 0, true), (2., -4.));
        assert_eq!(check(1, 1, false), (4., -4.));
        assert_eq!(check(1, 2, false), (4., 4.));
    }
}
