//! Vector prediction and reconstruction for field pictures.

use super::*;

struct FieldDirections {
    used: [bool; 2],
    both: bool,
    direct: bool,
}

impl Work<'_> {
    pub(super) fn residuals(
        &mut self,
        b: &mut Bits,
        k: usize,
        q: usize,
        mask: usize,
    ) -> Option<()> {
        for j in 0..6 {
            if mask & (32 >> j) != 0 {
                self.residual(b, k, j, q)?
            }
        }
        Some(())
    }
    pub(super) fn direct(&self, v: i32, dir: usize) -> i32 {
        let scale = self.p.fraction - 256 * dir as i32;
        if self.p.halfpel {
            2 * ((v * scale + 255) >> 9)
        } else {
            (v * scale + 128) >> 8
        }
    }
    // Use the corresponding field of the next anchor, or a line pair from a frame.
    fn direct_field(&mut self, k: usize) -> Option<()> {
        let own = usize::from(self.p.bottom);
        let next = self.refs[1]?;
        let (v, same) = match next.fields[own].get(k) {
            Some(&v) => v,
            // The other anchor consists of a frame.
            None => {
                let k =
                    (k / self.mw * 2).min(next.motion.len() / self.mw - 1) * self.mw + k % self.mw;
                (next.motion[k][0], true)
            }
        };
        for dir in 0..2 {
            let v = v.map(|v| self.direct(v, dir));
            self.mv[dir][4 * k..4 * k + 4].fill(v);
            self.same[dir][4 * k..4 * k + 4].fill(Some(same))
        }
        Some(())
    }
    pub(super) fn field_block(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        let modes = if p.mixed {
            &CODES.field_mixed
        } else {
            &CODES.field_one
        };
        let mode = modes[p.modes].read(b)?;
        if mode < 2 {
            let q = self.quantizer(b, k)?;
            let ac = b.flag()?;
            let mask = if mode == 1 {
                CODES.pattern[p.pattern].read(b)?
            } else {
                0
            };
            return self.intra_all(b, k, Intra { q, mask, ac });
        }
        let split = mode >= 6;

        let directions = self.field_directions(b, k, split)?;
        if directions.direct {
            self.direct_field(k)?;
        } else if split {
            self.split_field(b, k, directions.used)?;
        } else {
            self.whole_field(b, k, mode, &directions)?;
        }
        self.finish(b, k, directions.used, mode)
    }

    fn field_directions(&self, b: &mut Bits, k: usize, split: bool) -> Option<FieldDirections> {
        let p = self.p;
        // Predictions by direction.
        let mut used = [true, false];
        let mut both = false;
        let mut direct = false;
        if p.kind == B && !Self::flag(&p.kinds, b, k)? {
            used = [false, true];
            if !split {
                match table(b)? {
                    0 => (),
                    1 => {
                        direct = true;
                        used = [true; 2]
                    }
                    _ => {
                        used = [true; 2];
                        both = b.flag()?
                    }
                }
            }
        }

        Some(FieldDirections { used, both, direct })
    }

    fn split_field(&mut self, b: &mut Bits, k: usize, used: [bool; 2]) -> Option<()> {
        let p = self.p;
        let zero = ([0; 2], false);
        let mask = CODES.quad[p.fours].read(b)?;
        let dir = usize::from(!used[0]);
        for j in 0..4 {
            let d = if mask & (8 >> j) != 0 {
                self.delta(b)?
            } else {
                zero
            };
            self.field_vector(b, (k, j, true), dir, d)?
        }
        if p.kind == B {
            self.field_vector(b, (k, 0, false), 1 - dir, zero)?
        }

        Some(())
    }

    fn whole_field(
        &mut self,
        b: &mut Bits,
        k: usize,
        mode: usize,
        directions: &FieldDirections,
    ) -> Option<()> {
        let p = self.p;
        let zero = ([0; 2], false);
        let mut d = [zero; 2];
        let dir = usize::from(!directions.used[0]);
        if mode & 1 != 0 {
            d[dir] = self.delta(b)?
        }
        if directions.both {
            d[1] = self.delta(b)?
        }
        for (dir, d) in d.into_iter().enumerate() {
            if dir == 0 || p.kind == B {
                self.field_vector(b, (k, 0, false), dir, d)?
            }
        }

        Some(())
    }
    // Prediction and residual of a macroblock without intra blocks in
    // progressive pictures and fields, and what the filter needs.
    fn finish(&mut self, b: &mut Bits, k: usize, used: [bool; 2], mode: usize) -> Option<()> {
        let p = self.p;
        let split = mode >= 6;
        let coded = matches!(mode, 4 | 5 | 7);
        let mut out = [[0; 256]; 3];
        for dir in 0..2 {
            if used[dir] {
                self.compensate(k, dir, split, (&mut out, dir == 1 && used[0]))?
            }
        }
        self.put(k, &out);
        self.note(k);
        if coded {
            let mask = CODES.pattern[p.pattern].read(b)?;
            let q = self.quantizer(b, k)?;
            self.first_shape(b)?;
            self.residuals(b, k, q, mask)?
        }
        Some(())
    }
    // Remember the motion of a macroblock of a P picture.
    pub(super) fn note(&mut self, k: usize) {
        if self.p.kind != P {
            return;
        }
        let (v, same) = self.dominant(0, k);
        self.motion[k] = if self.p.field() {
            [v, [i32::from(!same); 2]]
        } else {
            [v; 2]
        };
        for j in 0..6 {
            let (x, y) = self.cell(k, j);
            let (plane, cols) = if j < 4 {
                (0, 2 * self.mw)
            } else {
                (j - 3, self.mw)
            };
            let (vector, same) = if j < 4 {
                (
                    self.mv[0][4 * k + j],
                    self.same[0][4 * k + j].unwrap_or(true),
                )
            } else {
                (v.map(halve), same)
            };
            let e = &mut self.edges[plane][y * cols + x];
            e.vector = vector.map(|v| v as i16);
            e.same = same
        }
    }
}
