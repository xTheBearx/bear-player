//! Prediction for progressive and interlaced P and B frames.

use super::*;

struct PredictedModes {
    intra: u8,
    mask: usize,
    coded: bool,
}

#[derive(Clone, Copy)]
struct FrameMode(usize);
impl FrameMode {
    fn paired(self) -> bool {
        matches!(self.0,5..=7|11..=13)
    }
    fn quad(self) -> bool {
        self.0 >= 8
    }
}

struct Directions {
    dirs: [usize; 2],
    both: bool,
    direct: bool,
}

impl Work<'_> {
    // Clamp a vector of a progressive picture to the surroundings of the
    // picture, sections 8.3.5.3.4 and 8.4.5.
    fn pull(v: i32, at: usize, count: usize, unit: i32, border: i32) -> i32 {
        let origin = unit * at as i32;
        v.clamp(-border - origin, unit * count as i32 - 4 - origin)
    }
    fn predicted_vector(
        &mut self,
        b: &mut Bits,
        k: usize,
        j: usize,
        split: bool,
        symbol: usize,
    ) -> Option<()> {
        let p = self.p;
        let (x, y) = (k % self.mw, k / self.mw);
        let d = self.difference(b, symbol % 37)?;
        let i = 4 * k + j;
        let [a, c, side] = self
            .neighbours(k, j, split)
            .map(|i| i.map(|i| self.mv[0][i]));
        let mut v = match (a, c, side) {
            (Some(a), c, Some(d)) => {
                let c = c.unwrap_or_default();
                [median(a[0], c[0], d[0]), median(a[1], c[1], d[1])]
            }
            (a, c, _) => a.or(c).unwrap_or_default(),
        };
        let border = if split { 28 } else { 60 };
        v[0] = Self::pull(v[0], 2 * x + j % 2, 2 * self.mw, 32, border);
        v[1] = Self::pull(v[1], 2 * y + j / 2, 2 * self.mh, 32, border);
        if let (Some(a), Some(c)) = (a, c)
            && [a, c]
                .iter()
                .any(|n| (v[0] - n[0]).abs() + (v[1] - n[1]).abs() > 32)
        {
            v = if b.flag()? { a } else { c }
        }
        for axis in 0..2 {
            v[axis] = wrap(v[axis] + d[axis], 1 << (WIDTHS[p.range][axis] - 1))
        }
        let end = if split { i + 1 } else { i + 4 };
        self.mv[0][i..end].fill(v);
        Some(())
    }
    fn predicted_modes(
        &mut self,
        b: &mut Bits,
        k: usize,
        split: bool,
        skipped: bool,
    ) -> Option<PredictedModes> {
        let p = self.p;
        let mut mask = if split && !skipped {
            book(b, 119 + p.pattern)?
        } else {
            0
        };
        let mut intra = 0u8;
        let mut coded = false;
        for j in 0..if split { 4 } else { 1 } {
            let symbol = if skipped || split && mask & (32 >> j) == 0 {
                0
            } else {
                book(b, 115 + p.vectors)? + 1
            };
            let more = symbol >= 37;
            if split && !more {
                mask &= !(32 >> j)
            }
            coded = more;
            if symbol % 37 == 36 {
                intra |= if split { 32 >> j } else { 63 };
                continue;
            }
            self.predicted_vector(b, k, j, split, symbol)?;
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
    pub(super) fn predicted(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        let split = p.mixed && Self::flag(&p.kinds, b, k)?;
        let skipped = Self::flag(&p.skips, b, k)?;
        let mut q = p.q;
        let PredictedModes {
            mut intra,
            mut mask,
            coded,
        } = self.predicted_modes(b, k, split, skipped)?;
        let mut ac = false;
        if split {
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
        } else if intra != 0 {
            self.intra[k] = 63;
            if !coded {
                q = self.quantizer(b, k)?
            }
            ac = b.flag()?;
            if coded {
                mask = book(b, 119 + p.pattern)?;
                q = self.quantizer(b, k)?
            }
            return self.intra_all(b, k, q, mask, ac);
        } else if coded {
            mask = book(b, 119 + p.pattern)?;
            q = self.quantizer(b, k)?;
            self.first_shape(b)?
        }
        self.note(k);
        if intra != 63 {
            let mut out = [[0; 256]; 3];
            self.compensate(k, 0, split, &mut out, false)?;
            self.put(k, &out)
        }
        for j in 0..6 {
            let on = mask & (32 >> j) != 0;
            if intra & (32 >> j) != 0 {
                self.intra_block(b, k, j, q, on, ac)?
            } else if on {
                self.residual(b, k, j, q)?
            }
        }
        Some(())
    }
    fn bidirectional_vectors(
        &mut self,
        k: usize,
        d: [Vector; 2],
        used: [bool; 2],
        direct: bool,
    ) -> Option<()> {
        let p = self.p;
        let (x, y) = (k % self.mw, k / self.mw);
        // Without a vector of its own a direction takes the direct one.
        let next = self.refs[1]?.motion.get(k)?[0];
        for dir in 0..2 {
            let mut v = next.map(|v| self.direct(v, dir));
            v[0] = Self::pull(v[0], x, self.mw, 64, 60);
            v[1] = Self::pull(v[1], y, self.mh, 64, 60);
            if used[dir] && !direct {
                let [a, c, side] = self
                    .neighbours(k, 0, false)
                    .map(|i| i.map(|i| self.mv[dir][i]));
                v = match (a, c, side) {
                    (Some(a), c, Some(d)) => {
                        let c = c.unwrap_or_default();
                        [median(a[0], c[0], d[0]), median(a[1], c[1], d[1])]
                    }
                    (a, c, _) => a.or(c).unwrap_or_default(),
                };
                let unit = if self.s.advanced { 64 } else { 32 };
                v[0] = Self::pull(v[0], x, self.mw, unit, unit - 4);
                v[1] = Self::pull(v[1], y, self.mh, unit, unit - 4);
                for axis in 0..2 {
                    v[axis] = wrap(v[axis] + d[dir][axis], 1 << (WIDTHS[p.range][axis] - 1))
                }
            }
            self.mv[dir][4 * k..4 * k + 4].fill(v)
        }
        Some(())
    }
    pub(super) fn bidirectional(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        let direct = Self::flag(&p.kinds, b, k)?;
        let skipped = Self::flag(&p.skips, b, k)?;
        let mut symbol = 0;
        if !direct && !skipped {
            symbol = book(b, 115 + p.vectors)? + 1
        }
        if symbol % 37 == 36 {
            let coded = symbol >= 37;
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
            return self.intra_all(b, k, q, mask, ac);
        }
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
        self.bidirectional_vectors(k, d, used, direct)?;
        let mut out = [[0; 256]; 3];
        for dir in 0..2 {
            if used[dir] {
                self.compensate(k, dir, false, &mut out, dir == 1 && used[0])?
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
    // Predict the vector of a block, or of a field of a macroblock, in an
    // interlaced frame. Figures 134–147: candidates for a frame average both
    // fields of the neighbouring column, those for a field keep its parity.
    fn frame_vector(&self, k: usize, slot: usize, dir: usize) -> Vector {
        let w = self.mw;
        let field = self.paired[k];
        let mut a = [[0; 2]; 3];
        let mut n = 0;
        let mut add = |k: usize, at: usize| {
            if self.intra[k] != 0 {
                return;
            }
            let v = &self.mv[dir][4 * k..4 * k + 4];
            a[n] = if !self.paired[k] {
                v[at]
            } else if field {
                v[(slot & 2) + (at & 1)]
            } else {
                let x = at & 1;
                std::array::from_fn(|j| (v[x][j] + v[2 + x][j] + 1) >> 1)
            };
            n += 1
        };
        if slot & 1 != 0 {
            add(k, slot - 1)
        } else if !k.is_multiple_of(w) {
            add(k - 1, slot + 1)
        }
        if !field && slot >= 2 {
            add(k, 0);
            add(k, 1)
        } else if k / w > self.top {
            add(k - w, 2 + (slot & 1));
            if k % w + 1 < w {
                add(k - w + 1, 2)
            } else if w > 1 {
                add(k - w - 1, 3)
            }
        }
        let middle = || std::array::from_fn(|j| median(a[0][j], a[1][j], a[2][j]));
        if !field {
            return if n < 2 { a[0] } else { middle() };
        }
        let same = |v: &Vector| v[1] & 4 == 0;
        let near = a[..n].iter().filter(|v| same(v)).count();
        if n == 3 && (near == 0 || near == 3) {
            return middle();
        }
        a[..n]
            .iter()
            .find(|v| same(v) == (near * 2 >= n))
            .copied()
            .unwrap_or_default()
    }
    fn directions(&self, b: &mut Bits, k: usize, two: bool) -> Option<Directions> {
        let p = self.p;
        let bidir = p.kind == B;
        let direct = bidir && Self::flag(&p.kinds, b, k)?;
        let mut used = [true, false];
        let mut switch = false;
        if direct {
            used = [true; 2]
        } else if bidir {
            let near = usize::from(p.fraction >= 128);
            used = match table(b)? {
                0 => [near == 0, near == 1],
                1 => [near == 1, near == 0],
                _ => [true; 2],
            };
            switch = two && used != [true; 2] && b.flag()?
        }
        let both = used == [true; 2];
        let dir = usize::from(!used[0]);
        let dirs = [dir, if switch { 1 - dir } else { dir }];
        Some(Directions { dirs, both, direct })
    }
    fn vector_mask(
        &self,
        b: &mut Bits,
        mode: FrameMode,
        skipped: bool,
        directions: &Directions,
    ) -> Option<usize> {
        let p = self.p;
        let quad = mode.quad();
        let two = mode.paired();
        // One bit for each vector, the first on top.
        let present = if skipped || directions.direct {
            0
        } else if quad || directions.both && two {
            CODES.quad[p.fours].read(b)?
        } else if directions.both || two {
            CODES.pair[p.twos].read(b)? << 2
        } else {
            usize::from(mode.0 < 3) << 3
        };
        Some(present)
    }
    fn frame_vectors(
        &mut self,
        b: &mut Bits,
        k: usize,
        mode: FrameMode,
        directions: &Directions,
        mut present: usize,
    ) -> Option<()> {
        let p = self.p;
        let bidir = p.kind == B;
        let quad = mode.quad();
        let two = mode.paired();
        let dirs = directions.dirs;
        let dir = dirs[0];
        let switch = dirs[0] != dirs[1];
        let both = directions.both;
        if directions.direct {
            let next = *self.refs[1]?.motion.get(k)?;
            for dir in 0..2 {
                for j in 0..4 {
                    let v = next[if two { j / 2 } else { 0 }];
                    self.mv[dir][4 * k + j] = v.map(|v| self.direct(v, dir))
                }
            }
            return Some(());
        }
        let mut vector = |w: &mut Self, b: &mut Bits, dir: usize, slot: usize, n: usize| {
            let mut v = w.frame_vector(k, slot, dir);
            if present & 8 != 0 {
                let (d, _) = w.delta(b)?;
                for axis in 0..2 {
                    v[axis] = wrap(v[axis] + d[axis], 1 << (WIDTHS[p.range][axis] - 1))
                }
            }
            present <<= 1;
            w.mv[dir][4 * k + slot..][..n].fill(v);
            Some(())
        };
        if quad {
            for part in 0..4 {
                vector(self, b, 0, part, 1)?
            }
        } else if two && both {
            for (dir, slot) in [(0, 0), (1, 0), (0, 2), (1, 2)] {
                vector(self, b, dir, slot, 2)?
            }
        } else if two {
            vector(self, b, dirs[0], 0, 2)?;
            vector(self, b, dirs[1], 2, 2)?;
            if switch {
                // Each direction repeats the only vector it has.
                let v = self.mv[dirs[0]][4 * k];
                self.mv[dirs[0]][4 * k + 2..4 * k + 4].fill(v);
                let v = self.mv[dirs[1]][4 * k + 2];
                self.mv[dirs[1]][4 * k..4 * k + 2].fill(v)
            } else if bidir {
                vector(self, b, 1 - dir, 0, 2)?;
                vector(self, b, 1 - dir, 2, 2)?
            }
        } else if both {
            vector(self, b, 0, 0, 4)?;
            vector(self, b, 1, 0, 4)?
        } else {
            vector(self, b, dir, 0, 4)?;
            if bidir {
                // Predicted like a first field, for the neighbours.
                self.paired[k] = true;
                let v = self.frame_vector(k, 0, 1 - dir);
                self.paired[k] = false;
                self.mv[1 - dir][4 * k..4 * k + 4].fill(v)
            }
        }
        Some(())
    }
    pub(super) fn frame_block(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        let bidir = p.kind == B;
        let skipped = Self::flag(&p.skips, b, k)?;
        // Up to three choices each for one vector, two or four vectors for
        // frames or fields, and intra.
        let kind = if skipped {
            2
        } else if p.mixed {
            CODES.four[p.modes].read(b)?
        } else {
            CODES.one[p.modes].read(b)?
        };
        if kind == if p.mixed { 14 } else { 8 } {
            self.fields[k] = b.flag()?;
            let mask = if b.flag()? {
                CODES.pattern[p.pattern].read(b)?
            } else {
                0
            };
            let ac = b.flag()?;
            let q = self.quantizer(b, k)?;
            return self.intra_all(b, k, q, mask, ac);
        }
        let mode = FrameMode(kind);
        let two = mode.paired();
        self.fields[k] = matches!(kind, 1 | 4 | 6 | 7 | 9 | 12 | 13);
        self.paired[k] = two;
        let directions = self.directions(b, k, two)?;
        let mask = if matches!(kind, 2 | 7 | 10 | 13) {
            0
        } else {
            CODES.pattern[p.pattern].read(b)?
        };
        let present = self.vector_mask(b, mode, skipped, &directions)?;
        self.frame_vectors(b, k, mode, &directions, present)?;
        let Directions { dirs, both, .. } = directions;
        if !bidir {
            self.motion[k] = [self.mv[0][4 * k], self.mv[0][4 * k + 2]]
        }
        let mut out = [[0; 256]; 3];
        self.interlaced(k, dirs, &mut out, false)?;
        if both {
            self.interlaced(k, [1; 2], &mut out, true)?
        }
        self.put(k, &out);
        if mask != 0 {
            let q = self.quantizer(b, k)?;
            self.first_shape(b)?;
            self.residuals(b, k, q, mask)?
        }
        Some(())
    }
}
