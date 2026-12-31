//! Prediction for progressive P and B frames.

use super::*;

struct PredictedModes {
    intra: u8,
    mask: usize,
    coded: bool,
}

struct Bidirectional {
    used: [bool; 2],
    coded: bool,
    d: [Vector; 2],
}

fn projected([a, c, side]: [Option<Vector>; 3]) -> Vector {
    match (a, c, side) {
        (Some(a), c, Some(d)) => {
            let c = c.unwrap_or_default();
            [median(a[0], c[0], d[0]), median(a[1], c[1], d[1])]
        }
        (a, c, _) => a.or(c).unwrap_or_default(),
    }
}

impl Work<'_> {
    // Clamp a vector of a progressive picture to the surroundings of the
    // picture, sections 8.3.5.3.4 and 8.4.5.
    fn pull(v: i32, at: usize, count: usize, (unit, border): (i32, i32)) -> i32 {
        let origin = unit * at as i32;
        v.clamp(-border - origin, unit * count as i32 - 4 - origin)
    }

    pub(super) fn apply_delta(&self, v: Vector, d: Vector) -> Vector {
        let widths = WIDTHS[self.p.range];
        [0, 1].map(|axis| wrap(v[axis] + d[axis], 1 << (widths[axis] - 1)))
    }

    fn predicted_vector(
        &mut self,
        b: &mut Bits,
        (k, j): (usize, usize),
        split: bool,
        symbol: usize,
    ) -> Option<()> {
        let (x, y) = (k % self.mw, k / self.mw);
        let d = self.difference(b, symbol % 37)?;
        let i = 4 * k + j;
        let [a, c, side] = self
            .neighbours(k, j, split)
            .map(|i| i.map(|i| self.mv[0][i]));
        let mut v = projected([a, c, side]);
        let border = if split { 28 } else { 60 };
        v[0] = Self::pull(v[0], 2 * x + j % 2, 2 * self.mw, (32, border));
        v[1] = Self::pull(v[1], 2 * y + j / 2, 2 * self.mh, (32, border));

        v = Self::hybrid(b, v, a, c)?;
        v = self.apply_delta(v, d);
        let end = if split { i + 1 } else { i + 4 };
        self.mv[0][i..end].fill(v);
        Some(())
    }

    fn vector_symbol(&self, b: &mut Bits, omit: bool) -> Option<usize> {
        if omit {
            Some(0)
        } else {
            Some(book(b, 115 + self.p.vectors)? + 1)
        }
    }

    fn predicted_mask(&self, b: &mut Bits, split: bool, skipped: bool) -> Option<usize> {
        if split && !skipped {
            book(b, 119 + self.p.pattern)
        } else {
            Some(0)
        }
    }

    fn predicted_modes(
        &mut self,
        b: &mut Bits,
        k: usize,
        split: bool,
        skipped: bool,
    ) -> Option<PredictedModes> {
        let mut mask = self.predicted_mask(b, split, skipped)?;
        let mut intra = 0u8;
        let mut coded = false;
        for j in 0..if split { 4 } else { 1 } {
            let omit = skipped || split && mask & (32 >> j) == 0;
            let symbol = self.vector_symbol(b, omit)?;
            let more = symbol >= 37;
            if split && !more {
                mask &= !(32 >> j)
            }
            coded = more;
            if symbol % 37 == 36 {
                intra |= if split { 32 >> j } else { 63 };
                continue;
            }
            self.predicted_vector(b, (k, j), split, symbol)?;
        }
        Some(PredictedModes { intra, mask, coded })
    }

    fn has_intra_neighbour(&self, k: usize, intra: u8) -> bool {
        (0..6).any(|j| {
            let cols = if j < 4 { 2 * self.mw } else { self.mw };
            let first = if j < 4 { 2 * self.top } else { self.top };
            let (x, y) = self.cell(k, j);
            let intra_at = |x: usize, y: usize| {
                let k = if j < 4 {
                    y / 2 * self.mw + x / 2
                } else {
                    y * cols + x
                };
                let j = if j < 4 { y % 2 * 2 + x % 2 } else { j };
                self.intra[k] & (32 >> j) != 0
            };
            intra & (32 >> j) != 0
                && (x > 0 && intra_at(x - 1, y) || y > first && intra_at(x, y - 1))
        })
    }

    /// With coded AC, the quantizer follows the mask. Otherwise it is
    /// signalled before the prediction flag.
    fn progressive_intra(&mut self, b: &mut Bits, k: usize, coded: bool) -> Option<()> {
        let p = self.p;
        let mut q = 0;
        if !coded {
            q = self.quantizer(b, k)?
        }
        let ac = b.flag()?;
        let mut mask = 0;
        if coded {
            mask = book(b, 119 + p.pattern)?;
            q = self.quantizer(b, k)?
        }
        self.intra_all(b, k, Intra { q, mask, ac })
    }

    fn split_modes(
        &mut self,
        b: &mut Bits,
        k: usize,
        mut intra: u8,
        mask: usize,
    ) -> Option<(u8, Intra)> {
        let mut q = self.p.q;
        let mut ac = false;
        let count = (intra & 60).count_ones();
        if count > 2 {
            intra |= 3
        }
        self.intra[k] = intra;
        let inter = mask & !(intra as usize) != 0;
        if intra != 0 || inter {
            q = self.quantizer(b, k)?;
            ac = self.has_intra_neighbour(k, intra) && b.flag()?
        }
        if inter {
            self.first_shape(b)?
        }

        Some((intra, Intra { q, mask, ac }))
    }

    pub(super) fn predicted(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        let split = p.mixed && Self::flag(&p.kinds, b, k)?;
        let skipped = Self::flag(&p.skips, b, k)?;

        let modes = self.predicted_modes(b, k, split, skipped)?;
        let mut intra = modes.intra;
        let mut details = Intra {
            q: p.q,
            mask: modes.mask,
            ac: false,
        };
        if split {
            (intra, details) = self.split_modes(b, k, intra, modes.mask)?;
        } else if intra != 0 {
            self.intra[k] = 63;
            return self.progressive_intra(b, k, modes.coded);
        } else if modes.coded {
            details.mask = book(b, 119 + p.pattern)?;
            details.q = self.quantizer(b, k)?;
            self.first_shape(b)?
        }
        self.apply_prediction(b, k, (split, intra), details)
    }

    fn apply_prediction(
        &mut self,
        b: &mut Bits,
        k: usize,
        (split, intra): (bool, u8),
        details: Intra,
    ) -> Option<()> {
        self.note(k);
        if intra != 63 {
            let mut out = [[0; 256]; 3];
            self.compensate(k, 0, split, (&mut out, false))?;
            self.put(k, &out)
        }
        for j in 0..6 {
            let on = details.mask & (32 >> j) != 0;
            if intra & (32 >> j) != 0 {
                self.intra_block(b, k, j, details)?
            } else if on {
                self.residual(b, k, j, details.q)?
            }
        }
        Some(())
    }
}

impl Work<'_> {
    fn bidirectional_vectors(
        &mut self,
        k: usize,
        d: [Vector; 2],
        used: [bool; 2],
        direct: bool,
    ) -> Option<()> {
        let (x, y) = (k % self.mw, k / self.mw);
        // Without a vector of its own a direction takes the direct one.
        let next = self.refs[1]?.motion.get(k)?[0];
        for dir in 0..2 {
            let mut v = next.map(|v| self.direct(v, dir));
            v[0] = Self::pull(v[0], x, self.mw, (64, 60));
            v[1] = Self::pull(v[1], y, self.mh, (64, 60));
            if used[dir] && !direct {
                let [a, c, side] = self
                    .neighbours(k, 0, false)
                    .map(|i| i.map(|i| self.mv[dir][i]));
                v = projected([a, c, side]);
                let unit = if self.s.advanced { 64 } else { 32 };
                v[0] = Self::pull(v[0], x, self.mw, (unit, unit - 4));
                v[1] = Self::pull(v[1], y, self.mh, (unit, unit - 4));
                v = self.apply_delta(v, d[dir]);
            }
            self.mv[dir][4 * k..4 * k + 4].fill(v)
        }
        Some(())
    }

    fn read_bidirectional(
        &self,
        b: &mut Bits,
        symbol: usize,
        direct: bool,
        skipped: bool,
    ) -> Option<Bidirectional> {
        let p = self.p;
        let first = self.difference(b, symbol % 37)?;
        let mut used = [true; 2];
        let mut d = [[0; 2]; 2];
        let mut coded = symbol >= 37;
        if direct {
            coded = !skipped
        } else {
            let near = usize::from(p.fraction >= 128);
            match table(b)? {
                0 => used[1 - near] = false,
                1 => used[near] = false,
                _ => (),
            }
            d[usize::from(used[1])] = first;
            if used == [true; 2] && coded {
                let symbol = book(b, 115 + p.vectors)? + 1;
                d[0] = self.difference(b, symbol % 37)?;
                coded = symbol >= 37
            }
        }
        Some(Bidirectional { used, d, coded })
    }

    pub(super) fn bidirectional(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        let direct = Self::flag(&p.kinds, b, k)?;
        let skipped = Self::flag(&p.skips, b, k)?;
        let symbol = self.vector_symbol(b, direct || skipped)?;
        if symbol % 37 == 36 {
            return self.progressive_intra(b, k, symbol >= 37);
        }
        let Bidirectional { d, used, coded } =
            self.read_bidirectional(b, symbol, direct, skipped)?;
        self.bidirectional_vectors(k, d, used, direct)?;
        let mut out = [[0; 256]; 3];
        for dir in 0..2 {
            if used[dir] {
                self.compensate(k, dir, false, (&mut out, dir == 1 && used[0]))?
            }
        }
        self.put(k, &out);
        if coded {
            let mask = book(b, 119 + p.pattern)?;
            let q = self.quantizer(b, k)?;
            self.first_shape(b)?;
            self.residuals(b, k, q, mask)?
        }
        Some(())
    }
}

#[test]
fn progressive_projection_preserves_the_missing_neighbour_rules() {
    let top = Some([7, -9]);
    let side = Some([12, 8]);
    let left = Some([5, 11]);
    assert_eq!(projected([None, None, side]), [0, 0]);
    assert_eq!(projected([top, None, side]), [7, 0]);
    assert_eq!(projected([None, left, side]), [5, 11]);
    assert_eq!(projected([top, left, None]), [7, -9]);
    assert_eq!(projected([top, left, side]), [7, 8]);
}
