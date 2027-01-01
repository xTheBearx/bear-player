//! Prediction for interlaced VC-1 frames.
use super::*;

#[derive(Clone, Copy)]
struct FrameMode(usize);
impl FrameMode {
    fn paired(self) -> bool {
        matches!(self.0, 5..=7 | 11..=13)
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

fn choose_frame(a: [Vector; 3], n: usize, field: bool) -> Vector {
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

/// A vector mask is consumed in transmission order, which can alternate
/// directions between the two slots of one field.
struct VectorRun {
    k: usize,
    present: usize,
}

impl VectorRun {
    fn vector(
        &mut self,
        w: &mut Work,
        b: &mut Bits,
        dir: usize,
        (slot, n): (usize, usize),
    ) -> Option<()> {
        let k = self.k;
        let mut v = w.frame_vector(k, slot, dir);
        if self.present & 8 != 0 {
            let (d, _) = w.delta(b)?;
            v = w.apply_delta(v, d);
        }
        self.present <<= 1;
        w.mv[dir][4 * k + slot..][..n].fill(v);
        Some(())
    }

    fn pair(&mut self, w: &mut Work, b: &mut Bits, dirs: [usize; 2]) -> Option<()> {
        let k = self.k;
        let dir = dirs[0];
        self.vector(w, b, dirs[0], (0, 2))?;
        self.vector(w, b, dirs[1], (2, 2))?;
        if dirs[0] != dirs[1] {
            // Each direction repeats the only vector it has.
            let v = w.mv[dirs[0]][4 * k];
            w.mv[dirs[0]][4 * k + 2..4 * k + 4].fill(v);
            let v = w.mv[dirs[1]][4 * k + 2];
            w.mv[dirs[1]][4 * k..4 * k + 2].fill(v)
        } else if w.p.kind == B {
            self.vector(w, b, 1 - dir, (0, 2))?;
            self.vector(w, b, 1 - dir, (2, 2))?;
        }
        Some(())
    }

    fn single(&mut self, w: &mut Work, b: &mut Bits, dir: usize) -> Option<()> {
        let k = self.k;
        self.vector(w, b, dir, (0, 4))?;
        if w.p.kind == B {
            // Predicted like a first field, for the neighbours.
            w.paired[k] = true;
            let v = w.frame_vector(k, 0, 1 - dir);
            w.paired[k] = false;
            w.mv[1 - dir][4 * k..4 * k + 4].fill(v)
        }
        Some(())
    }
}

impl Work<'_> {
    fn candidate(
        &self,
        (k, at): (usize, usize),
        dir: usize,
        field: bool,
        slot: usize,
    ) -> Option<Vector> {
        if self.intra[k] != 0 {
            return None;
        }
        let v = &self.mv[dir][4 * k..4 * k + 4];
        Some(if !self.paired[k] {
            v[at]
        } else if field {
            v[(slot & 2) + (at & 1)]
        } else {
            let x = at & 1;
            std::array::from_fn(|j| (v[x][j] + v[2 + x][j] + 1) >> 1)
        })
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
            if let Some(v) = self.candidate((k, at), dir, field, slot) {
                a[n] = v;
                n += 1;
            }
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
        choose_frame(a, n, field)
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

    fn direct_vectors(&mut self, k: usize, two: bool) -> Option<()> {
        let next = *self.refs[1]?.motion.get(k)?;
        for dir in 0..2 {
            for j in 0..4 {
                let v = next[if two { j / 2 } else { 0 }];
                self.mv[dir][4 * k + j] = v.map(|v| self.direct(v, dir))
            }
        }

        Some(())
    }

    fn frame_vectors(
        &mut self,
        b: &mut Bits,
        k: usize,
        (mode, present): (FrameMode, usize),
        directions: &Directions,
    ) -> Option<()> {
        let two = mode.paired();
        if directions.direct {
            return self.direct_vectors(k, two);
        }
        let mut run = VectorRun { k, present };
        if mode.quad() {
            for part in 0..4 {
                run.vector(self, b, 0, (part, 1))?;
            }
        } else if two && directions.both {
            for (dir, slot) in [(0, 0), (1, 0), (0, 2), (1, 2)] {
                run.vector(self, b, dir, (slot, 2))?;
            }
        } else if two {
            run.pair(self, b, directions.dirs)?;
        } else if directions.both {
            run.vector(self, b, 0, (0, 4))?;
            run.vector(self, b, 1, (0, 4))?;
        } else {
            run.single(self, b, directions.dirs[0])?;
        }
        Some(())
    }

    fn frame_intra(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        self.fields[k] = b.flag()?;
        let mask = if b.flag()? {
            CODES.pattern[p.pattern].read(b)?
        } else {
            0
        };
        let ac = b.flag()?;
        let q = self.quantizer(b, k)?;
        self.intra_all(b, k, Intra { q, mask, ac })
    }

    pub(super) fn frame_block(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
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
            return self.frame_intra(b, k);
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

        self.frame_vectors(b, k, (mode, present), &directions)?;
        self.finish_frame(b, k, mask, directions)
    }

    fn finish_frame(
        &mut self,
        b: &mut Bits,
        k: usize,
        mask: usize,
        directions: Directions,
    ) -> Option<()> {
        let bidir = self.p.kind == B;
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

#[test]
fn tied_fields_choose_same_parity_before_taking_a_median() {
    let candidates = [[30, 4], [12, 0], [0, 0]];
    assert_eq!(choose_frame(candidates, 0, true), [0, 0]);
    assert_eq!(choose_frame(candidates, 2, true), [12, 0]);
    assert_eq!(choose_frame(candidates, 3, true), [12, 0]);
    let all = [[30, 4], [12, 12], [18, -4]];
    assert_eq!(choose_frame(all, 3, true), [18, 4]);
    assert_eq!(choose_frame(all, 1, false), [30, 4]);
}
