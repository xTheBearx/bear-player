//! Read scalefactors and quantized coefficients in bit-reservoir order.
use super::{Bits, Info, NOWHERE, Scales};

type Plan = (usize, [usize; 4], [[usize; 4]; 3]);
fn intensity_plan(sc: usize) -> Plan {
    match sc / 2 {
        v @ 0..=179 => (
            6 * v,
            [5, 6, 6, 6],
            [[7, 7, 7, 0], [12, 12, 12, 0], [6, 15, 12, 0]],
        ),
        v @ 180..=243 => (
            4 * (v - 180),
            [4, 4, 4, 4],
            [[6, 6, 6, 3], [12, 9, 9, 6], [6, 12, 9, 6]],
        ),
        v => (
            (v - 244) * 4,
            [4, 3, 2, 2],
            [[8, 8, 5, 0], [15, 12, 9, 0], [6, 18, 9, 0]],
        ),
    }
}
impl Info {
    fn plan(&self, intensity: bool) -> Plan {
        // ISO 13818-3 scalefactor_compress selects four mixed-radix lengths.
        match self.sc {
            v if intensity => intensity_plan(v),
            0..=399 => (
                self.sc,
                [5, 5, 4, 4],
                [[6, 5, 5, 5], [9, 9, 9, 9], [6, 9, 9, 9]],
            ),
            400..=499 => (
                self.sc - 400,
                [5, 5, 4, 1],
                [[6, 5, 7, 3], [9, 9, 12, 6], [6, 9, 12, 6]],
            ),
            _ => (
                self.sc - 500,
                [4, 3, 1, 1],
                [[11, 10, 0, 0], [18, 18, 0, 0], [15, 18, 0, 0]],
            ),
        }
    }
    fn low_rate(&self, r: &mut Bits, scales: &mut Scales, intensity: bool) -> Option<()> {
        let (mut packed, radix, counts) = self.plan(intensity);
        let mut widths = [0; 4];
        for j in (0..4).rev() {
            widths[j] = packed % radix[j];
            packed /= radix[j]
        }
        let layout = if self.kind != 2 {
            0
        } else if self.mixed {
            2
        } else {
            1
        };
        let mut values = [0; 36];
        let mut k = 0;
        for (n, width) in counts[layout].into_iter().zip(widths) {
            for _ in 0..n {
                values[k] = r.get(width)?;
                // The largest value marks a band without a position.
                if intensity && width > 0 && values[k] == (1 << width) - 1 {
                    values[k] = NOWHERE
                }
                k += 1
            }
        }
        self.store(scales, &values, layout);
        Some(())
    }
    fn store(&self, scales: &mut Scales, values: &[usize; 36], layout: usize) {
        let Scales { long: sf, short } = scales;
        if layout == 0 {
            sf[..21].copy_from_slice(&values[..21])
        } else {
            if self.mixed {
                sf[..6].copy_from_slice(&values[..6])
            }
            let mut k = if self.mixed { 6 } else { 0 };
            for row in &mut short[if self.mixed { 3 } else { 0 }..12] {
                row.copy_from_slice(&values[k..k + 3]);
                k += 3
            }
        }
    }
    fn mpeg_one(&self, r: &mut Bits, scales: &mut Scales, reuse: usize) -> Option<()> {
        let Scales { long: sf, short } = scales;
        let a = [0, 0, 0, 0, 3, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4][self.sc];
        let b = [0, 1, 2, 3, 0, 1, 2, 3, 1, 2, 3, 1, 2, 3, 2, 3][self.sc];

        if self.kind == 2 {
            return self.brief(r, sf, short, (a, b));
        }
        for (j, (start, end)) in [(0, 6), (6, 11), (11, 16), (16, 21)]
            .into_iter()
            .enumerate()
        {
            if reuse & (8 >> j) != 0 {
                continue;
            }
            let width = if j < 2 { a } else { b };
            for v in &mut sf[start..end] {
                *v = r.get(width)?
            }
        }
        Some(())
    }
    fn brief(
        &self,
        r: &mut Bits,
        sf: &mut [usize; 23],
        short: &mut [[usize; 3]; 13],
        (a, b): (usize, usize),
    ) -> Option<()> {
        if self.mixed {
            for v in &mut sf[..8] {
                *v = r.get(a)?
            }
        }
        for (j, row) in short
            .iter_mut()
            .enumerate()
            .take(12)
            .skip(self.first_short())
        {
            for v in row {
                *v = r.get(if j < 6 { a } else { b })?
            }
        }
        Some(())
    }
    fn pair_book(id: usize) -> Option<(usize, usize)> {
        Some(match id {
            1..=3 => (id - 1, 0),
            5..=13 => (id - 2, 0),
            15 => (12, 0),
            16..=23 => (13, [1, 2, 3, 4, 6, 8, 10, 13][id - 16]),
            24..=31 => (14, [4, 5, 6, 7, 8, 9, 11, 13][id - 24]),
            _ => return None,
        })
    }
    fn pairs(&self, r: &mut Bits, q: &mut [i32; 576]) -> Option<usize> {
        let mut n = 0;
        'pairs: for _ in 0..self.pairs {
            let id = self.books[self.split.partition_point(|&k| k <= n)];
            if id != 0 {
                let (book, extra) = Self::pair_book(id)?;
                // Damaged granules may exceed their length. Keep the rest.
                let Some(code) = r.code(book) else {
                    break;
                };
                for (j, v) in [code >> 4, code & 15].into_iter().enumerate() {
                    let Some(value) = Self::signed(r, v, extra) else {
                        break 'pairs;
                    };
                    q[n + j] = value;
                }
            }
            n += 2
        }
        Some(n)
    }
    fn signed(r: &mut Bits, mut v: usize, extra: usize) -> Option<i32> {
        if v == 15 {
            v += r.get(extra)?;
        }
        let negative = v != 0 && r.flag()?;
        Some(if negative { -(v as i32) } else { v as i32 })
    }
    fn quads(&self, r: &mut Bits, q: &mut [i32; 576], mut n: usize) {
        'quad: while n <= 572 && r.pos < r.end {
            let Some(v) = r.code(self.quad) else { break };
            let mut tmp = [0; 4];
            for (j, value) in tmp.iter_mut().enumerate() {
                if v & (8 >> j) == 0 {
                    continue;
                }
                *value = match r.flag() {
                    Some(true) => -1,
                    Some(false) => 1,
                    None => break 'quad,
                }
            }
            q[n..n + 4].copy_from_slice(&tmp);
            n += 4
        }
    }
    pub(super) fn spectral(
        &self,
        r: &mut Bits,
        rate: usize,
        scales: &mut Scales,
        (reuse, intensity): (usize, bool),
    ) -> Option<[f64; 576]> {
        if reuse == 0 {
            scales.short = [[0; 3]; 13]
        }
        if rate >= 3 {
            self.low_rate(r, scales, intensity)?;
        } else {
            self.mpeg_one(r, scales, reuse)?;
        }
        let mut q = [0i32; 576];
        let n = self.pairs(r, &mut q)?;
        self.quads(r, &mut q, n);
        Some(self.reconstruct(rate, scales, &q))
    }
    fn reconstruct(&self, rate: usize, scales: &Scales, q: &[i32; 576]) -> [f64; 576] {
        let mut x = [0.; 576];
        let mut k = 0;
        self.bands(rate, scales, |band| {
            let g =
                self.gain - band.offset - self.scale * (band.position.min(64) + band.pre) as i32;
            let factor = 2f64.powf(g as f64 / 4.);
            for i in band.indices() {
                let v = q[k] as f64;
                x[i] = v.signum() * v.abs().powf(4. / 3.) * factor;
                k += 1
            }
        });
        x
    }
}
