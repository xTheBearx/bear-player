//! VP6 motion vector candidates, differences and four-vector prediction.
use super::*;

impl Decoder {
    /// Find the two closest different vectors around a macroblock that refer
    /// to the same picture. Returns the context they give and whether the
    /// first one is next to it.
    pub(super) fn candidates(
        &self,
        [col, row]: [usize; 2],
        from: usize,
    ) -> ([Vector; 2], usize, bool) {
        let mut found = [[0; 2]; 2];
        let (mut n, mut close) = (0, false);
        for (i, [dx, dy]) in NEAR.iter().enumerate() {
            let x = col.wrapping_add_signed(*dx as isize);
            let y = row.wrapping_add_signed(*dy as isize);
            if x >= self.cols || y >= self.rows {
                continue;
            }
            let (kind, v) = self.motion[y * self.cols + x];
            if SOURCE[kind as usize] != from || v == found[0] || v == [0; 2] {
                continue;
            }
            found[n] = v;
            n += 1;
            if n == 2 {
                break;
            }
            close = i < 2
        }
        (found, [1, 2, 0][n], close)
    }
    /// Read a vector as the difference to the first candidate.
    fn delta(&self, r: &mut Reader, first: Vector, close: bool) -> Vector {
        let mut v = if close { first } else { [0; 2] };
        for (i, v) in v.iter_mut().enumerate() {
            let [long, sign] = self.models.long[i];
            let d = if r.bit(long) {
                let p = &self.models.full[i];
                let mut d = [0, 1, 2, 7, 6, 5, 4]
                    .iter()
                    .fold(0, |d, &k| d | (r.bit(p[k]) as i16) << k);
                // Otherwise the number would have had a short code.
                if d & 0xf0 == 0 || r.bit(p[3]) {
                    d |= 8
                }
                d
            } else {
                r.tree(&DELTA_TREE, &self.models.short[i]) as i16
            };
            let minus = d != 0 && r.bit(sign);
            *v = v.wrapping_add(if minus { -d } else { d })
        }
        v
    }

    fn next_kind(&self, p: &mut Parts, context: usize) -> u8 {
        let r = &mut p.r;
        let model = &self.models.kinds[context][p.kind as usize];
        if !r.bit(model[0]) {
            p.kind = r.tree(&KIND_TREE, &model[1..]) as u8
        }
        p.kind
    }

    /// Read the kind of a macroblock and its vectors.
    pub(super) fn motion(
        &mut self,
        p: &mut Parts,
        at: [usize; 2],
        vectors: &mut [Vector; 6],
    ) -> u8 {
        let (mut found, context, mut close) = self.candidates(at, 1);
        let kind = self.next_kind(p, context);
        let r = &mut p.r;
        let place = at[1] * self.cols + at[0];
        if SOURCE[kind as usize] == 2 && kind != GOLDEN_STILL {
            (found, _, close) = self.candidates(at, 2)
        }

        let whole = match kind {
            STILL | INTRA | GOLDEN_STILL => [0; 2],
            DELTA | GOLDEN_DELTA => self.delta(r, found[0], close),
            FIRST | GOLDEN_FIRST => found[0],
            FOUR => {
                self.four(r, found, close, vectors);
                self.motion[place] = (kind, vectors[3]);
                return kind;
            }

            _ => found[1],
        };
        self.motion[place] = (kind, whole);
        *vectors = [whole; 6];
        kind
    }

    /// Read all luma modes before consuming any vector differences.
    fn four(&self, r: &mut Reader, found: [Vector; 2], close: bool, vectors: &mut [Vector; 6]) {
        let kinds = [(); 4].map(|_| match r.take(2) {
            0 => STILL,
            n => n as u8 + 1,
        });
        let mut sum = [0i32; 2];
        for (v, kind) in vectors.iter_mut().zip(kinds) {
            *v = match kind {
                STILL => [0; 2],
                DELTA => self.delta(r, found[0], close),
                SECOND => found[1],
                _ => found[0],
            };
            for (s, v) in sum.iter_mut().zip(v) {
                *s += *v as i32
            }
        }
        // Halves are rounded away from zero.
        let mean = sum.map(|s| ((s + 2 - (s <= 0) as i32) >> 2) as i16);
        (vectors[4], vectors[5]) = (mean, mean);
    }
}
