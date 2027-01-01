//! Decode AAC window groups, spectral coefficients and temporal noise filters.

use super::*;

impl Windows {
    pub(super) fn parse(r: &mut Bits, c: Context) -> Option<Self> {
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
            w.read_groups(r)?;
        } else if r.flag()? {
            w.prediction(r, c)?;
        }
        Some(w)
    }
    fn read_groups(&mut self, r: &mut Bits) -> Option<()> {
        for _ in 0..7 {
            if r.flag()? {
                *self.groups.last_mut()? += 1
            } else {
                self.groups.push(1)
            }
        }
        Some(())
    }
    fn prediction(&mut self, r: &mut Bits, c: Context) -> Option<()> {
        let max = self.max;
        match c.object {
            1 => {
                if r.flag()? {
                    self.reset = r.get(5)?;
                    if !(1..=30).contains(&self.reset) {
                        return None;
                    }
                }
                let mut used = vec![];
                for _ in 0..max.min(PREDICTED[c.idx]) {
                    used.push(r.flag()?)
                }
                self.predict = Some(used)
            }
            4 => {
                self.predicted = true;
                if r.flag()? {
                    self.ltp = Some(Ltp::parse(r, max)?)
                }
            }
            _ => return None,
        }
        Some(())
    }
    pub(super) fn bands(&self) -> Vec<(usize, usize, usize)> {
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
fn section_size(r: &mut Bits, width: usize, limit: usize) -> Option<usize> {
    let mut n = 0;
    loop {
        let chunk = r.get(width)?;
        n += chunk;
        if n > limit {
            return None;
        }
        if chunk != (1 << width) - 1 {
            return (n > 0).then_some(n);
        }
    }
}

impl Windows {
    fn sections(&self, r: &mut Bits) -> Option<Vec<usize>> {
        let width = if self.seq == 2 { 3 } else { 5 };
        let mut books = vec![];
        for _ in &self.groups {
            let end = books.len() + self.max;
            while books.len() < end {
                let cb = r.get(4)?;
                if cb == 12 {
                    return None;
                }

                let n = section_size(r, width, end - books.len())?;
                books.resize(books.len() + n, cb)
            }
        }
        Some(books)
    }
    fn pulses(&self, r: &mut Bits) -> Option<Vec<(usize, i32)>> {
        let mut pulses = vec![];
        if r.flag()? {
            if self.seq == 2 {
                return None;
            }
            let n = 1 + r.get(2)?;
            let mut line = *self.edges.get(r.get(6)?)?;
            for _ in 0..n {
                line += r.get(5)?;
                pulses.push((line, r.get(4)? as i32))
            }
        }

        Some(pulses)
    }
    fn filters(&self, r: &mut Bits, idx: usize) -> Option<Vec<Filter>> {
        let short = self.seq == 2;
        let mut filters = vec![];
        if !r.flag()? {
            return Some(filters);
        }
        let limit = if short {
            [9, 9, 10, 14, 14, 14, 14, 14, 14, 14, 14, 14, 14][idx]
        } else {
            [31, 31, 34, 40, 42, 51, 46, 46, 42, 42, 42, 39, 39][idx]
        };

        for win in 0..if short { 8 } else { 1 } {
            let bound = |s: usize| win * self.step + self.edges[s.min(self.max).min(limit)];
            filters.extend(self.window_filters(r, bound)?);
        }
        Some(filters)
    }

    fn window_filters(&self, r: &mut Bits, bound: impl Fn(usize) -> usize) -> Option<Vec<Filter>> {
        let mut filters = vec![];
        let short = self.seq == 2;
        let count = r.get(if short { 1 } else { 2 })?;
        if count == 0 {
            return Some(filters);
        }
        let precision = 3 + r.get(1)?;
        let mut top = self.edges.len() - 1;
        for _ in 0..count {
            let bottom = top.saturating_sub(r.get(if short { 4 } else { 6 })?);
            let order = r.get(if short { 3 } else { 5 })?;
            if order > if short { 7 } else { 20 } {
                return None;
            }
            if order > 0 {
                let reverse = r.flag()?;
                let lpc = coefficients(r, precision, order)?;
                filters.push(Filter {
                    start: bound(bottom),
                    end: bound(top),
                    reverse,
                    lpc,
                })
            }
            top = bottom
        }

        Some(filters)
    }
}

fn coefficients(r: &mut Bits, precision: usize, order: usize) -> Option<Vec<f64>> {
    let n = precision - r.get(1)?;
    let mut lpc = vec![];
    for _ in 0..order {
        let mut v = r.get(n)? as i32;
        if v >= 1 << (n - 1) {
            v -= 1 << n
        }
        let k = (PI * v as f64 / ((1i32 << precision) + if v < 0 { 1 } else { -1 }) as f64).sin();
        let old = lpc.clone();
        for (i, a) in lpc.iter_mut().enumerate() {
            *a += k * old[old.len() - 1 - i]
        }
        lpc.push(k)
    }

    Some(lpc)
}

fn delta(r: &mut Bits, cb: usize, first: &mut bool) -> Option<i32> {
    Some(if cb == 0 {
        0
    } else if cb == 13 && *first {
        *first = false;
        r.get(9)? as i32 - 256
    } else {
        r.code(17)? as i32 - 60
    })
}
fn factors(r: &mut Bits, books: &[usize], mut sf: i32) -> Option<Vec<f64>> {
    let mut noise = sf - 90;
    let mut first = true;
    let mut intensity = 0;
    let mut gain = vec![];
    for &cb in books {
        let d = delta(r, cb, &mut first)?;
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
                u8::try_from(sf).ok()?;
                sf - 100
            }
        };
        gain.push(2f64.powf(exponent as f64 / 4.))
    }

    Some(gain)
}

fn noise(x: &mut [f64], gain: f64, rng: &mut u32) {
    let mut energy = 0.;
    for v in &mut *x {
        *rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
        *v = (*rng as i32) as f64;
        energy += *v * *v
    }
    let scale = gain / energy.sqrt();
    for v in &mut *x {
        *v *= scale
    }
}

fn escape(r: &mut Bits, group: &mut [i32]) -> Option<()> {
    for v in group {
        if v.abs() != 16 {
            continue;
        }
        let mut n = 4;
        while r.flag()? {
            n += 1;
            if n > 12 {
                return None;
            }
        }
        *v = v.signum() * ((1 << n) + r.get(n)? as i32)
    }
    Some(())
}

fn signs(r: &mut Bits, group: &mut [i32]) -> Option<()> {
    for v in group.iter_mut().filter(|v| **v != 0) {
        if r.flag()? {
            *v = -*v;
        }
    }
    Some(())
}
fn radix(cb: usize) -> i32 {
    match cb {
        1..=4 => 3,
        5 | 6 => 9,
        7 | 8 => 8,
        9 | 10 => 13,
        _ => 17,
    }
}
fn quantized(r: &mut Bits, q: &mut [i32], cb: usize) -> Option<()> {
    let stride = if cb < 5 { 4 } else { 2 };
    let radix = radix(cb);
    let signed = matches!(cb, 1 | 2 | 5 | 6);
    for group in q.chunks_exact_mut(stride) {
        let mut symbol = r.code(17 + cb)? as i32;
        for v in group.iter_mut().rev() {
            *v = symbol % radix - if signed { radix / 2 } else { 0 };
            symbol /= radix
        }

        if !signed {
            signs(r, group)?;
        }
        if cb == 11 {
            escape(r, group)?
        }
    }
    Some(())
}

impl Channel {
    pub(super) fn parse(
        r: &mut Bits,
        c: Context,
        common: Option<&Windows>,
        rng: &mut u32,
    ) -> Option<Self> {
        let sf = r.get(8)? as i32;
        let w = match common {
            Some(v) => v.clone(),
            None => Windows::parse(r, c)?,
        };

        let books = w.sections(r)?;
        let gain = factors(r, &books, sf)?;
        let pulses = w.pulses(r)?;
        let filters = w.filters(r, c.idx)?;
        if r.flag()? {
            return None;
        }
        let mut channel = Self {
            w,
            books,
            gain,
            x: [0.; 1024],
            filters,
        };
        channel.spectral_data(r, pulses, rng)?;
        Some(channel)
    }

    fn spectral_data(
        &mut self,
        r: &mut Bits,
        pulses: Vec<(usize, i32)>,
        rng: &mut u32,
    ) -> Option<()> {
        let Self {
            w, books, gain, x, ..
        } = self;
        let mut q = [0i32; 1024];
        for (i, start, end) in w.bands() {
            match books[i] {
                13 => noise(&mut x[start..end], gain[i], rng),
                0 | 14.. => (),
                cb => quantized(r, &mut q[start..end], cb)?,
            }
        }
        for (i, d) in pulses {
            let v = q.get_mut(i)?;
            *v += if *v > 0 { d } else { -d }
        }
        self.dequantize(&q);
        Some(())
    }
    fn dequantize(&mut self, q: &[i32; 1024]) {
        let Self {
            w, books, gain, x, ..
        } = self;
        for (i, start, end) in w.bands() {
            if books[i] == 13 {
                continue;
            }
            for j in start..end {
                let v = POWERS
                    .get(q[j].unsigned_abs() as usize)
                    .copied()
                    .unwrap_or_default();
                x[j] = if q[j] < 0 { -v } else { v } * gain[i]
            }
        }
    }
    /// Undo temporal noise shaping, or apply it to a prediction.
    pub(super) fn filter(&self, x: &mut [f64; 1024], forward: bool) {
        for f in &self.filters {
            f.apply(&mut x[f.start..f.end], forward);
        }
    }
}
impl Filter {
    fn apply(&self, slice: &mut [f64], forward: bool) {
        if self.reverse {
            slice.reverse()
        }
        for step in 0..slice.len() {
            let j = if forward {
                slice.len() - 1 - step
            } else {
                step
            };
            for k in 0..j.min(self.lpc.len()) {
                let v = self.lpc[k] * slice[j - 1 - k];
                slice[j] += if forward { v } else { -v }
            }
        }
        if self.reverse {
            slice.reverse()
        }
    }
}
static POWERS: LazyLock<Vec<f64>> =
    LazyLock::new(|| (0..8208).map(|i| (i as f64).powf(4. / 3.)).collect());
