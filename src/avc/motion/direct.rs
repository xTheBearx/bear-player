//! Spatial and temporal direct prediction for B slices.
use super::*;
/// Motion of the first picture of list 1, and whether it is a field pair.
type Beside<'a> = Option<(Past<'a>, bool)>;
/// Colocated block: reference index, vector and picture code.
type Colocated = Option<(i8, Vector, u32)>;

impl<P: Sample> Slice<'_, '_, P> {
    fn colocated_row(&self, y: usize, paired: bool, fields: bool) -> (usize, usize) {
        let first = &self.i.refs[1][0];
        let s = &self.s;
        let base = s.y & !1;
        match (s.field, fields) {
            (true, true) if self.i.header.field() && paired => {
                (base + (first.side == 2) as usize, y)
            }
            (true, true) | (false, false) => (s.y, y),
            (true, false) => (base + y / 2, y * 2 % 4),
            (false, true) => {
                // Use the field that is closer in time.
                let now = self.i.poc[0].min(self.i.poc[1]);
                let far = |i: usize| (first.poc[i] as i64 - now as i64).abs();
                let second = far(0) >= far(1);
                (base + second as usize, s.y % 2 * 2 + y / 2)
            }
        }
    }
    /// Block of the first list 1 picture at the same place, section 8.4.1.2.1.
    fn colocated(&self, (motion, paired): &(Past, bool), x: usize, y: usize) -> Colocated {
        let paired = *paired;
        let s = &self.s;
        let w = self.cols;
        let fields = motion.kind[s.at] & FIELD != 0;
        let (row, y) = self.colocated_row(y, paired, fields);
        let mb = row * w + s.x;
        if motion.kind[mb] & INTRA != 0 || motion.slice[mb] == 0 {
            return None;
        }
        let b = y / 2 * 2 + x / 2;
        let l = (motion.refs[0][mb][b] < 0) as usize;
        let r = motion.refs[l][mb][b];
        if r < 0 {
            return None;
        }
        let list = &motion.lists[motion.slice[mb] as usize - 1][l];
        let code = if fields && !paired {
            // A field macroblock of a frame names fields by parity.
            let side = 1 << ((row % 2) ^ (r as usize & 1));
            list[r as usize / 2] & !3 | side
        } else {
            list[r as usize]
        };
        Some((r, motion.vectors[l][mb][y * 4 + x], code))
    }
    /// Motion of the first list 1 picture, once it is known at this place.
    fn beside<'a>(first: &'a Ref, own: &'a Motion, plane: usize, row: usize) -> Beside<'a> {
        match &first.pic {
            None => Some((own.past(), true)),
            Some(_) if first.missing => None,
            Some(pic) => {
                pic.rows.wait(row + 1);
                Some((pic.motion[plane].past(), first.paired))
            }
        }
    }
    /// Which motion belongs to this colour plane.
    fn sheet(&self) -> usize {
        self.i.header.plane.min(2) * self.i.sps.separate as usize
    }
    /// The last row whose motion counts here.
    fn low(&self) -> usize {
        self.s.y | !self.i.sps.frame_only as usize
    }
    /// Derive the motion of the 8x8 blocks in `mask` without coded data.
    pub fn direct(&mut self, mask: u8) {
        let whole = mask == 15;
        if whole {
            self.part_count = 0
        }
        if self.i.header.spatial {
            self.spatial(mask)
        } else {
            self.temporal(mask)
        }
        if whole && self.uniform() {
            self.parts[0] = [0, 0, 4, 4];
            self.part_count = 1
        } else {
            self.kind |= SPLIT;
            if !self.i.sps.direct8 {
                self.kind |= FINE
            }
        }
    }
    fn uniform(&self) -> bool {
        (0..2).all(|l| {
            let (r, v) = (&self.c.refs[l], &self.c.vectors[l]);
            (0..4).all(|y| {
                let row = cell(0, y)..cell(4, y);
                r[row.clone()] == [r[12]; 4] && v[row] == [v[12]; 4]
            })
        })
    }
    /// Units with their own colocated block, as (block, column, row, shape).
    fn units(&self, mask: u8) -> impl Iterator<Item = (usize, usize, [u8; 4])> + use<P> {
        let large = self.i.sps.direct8;
        (0..16u8).filter_map(move |i| {
            let k = i / 4;
            if mask >> k & 1 == 0 || large && i % 4 != 0 {
                return None;
            }
            let (x, y) = (k % 2 * 2, k / 2 * 2);
            Some(if large {
                // The corner of the macroblock represents the 8x8 block.
                (k as usize % 2 * 3, k as usize / 2 * 3, [x, y, 2, 2])
            } else {
                let (x, y) = (x + i % 2, y + i / 2 % 2);
                (x as usize, y as usize, [x, y, 1, 1])
            })
        })
    }
    fn set(&mut self, s: [u8; 4], refs: [i8; 2], vectors: [Vector; 2]) {
        for l in 0..2 {
            for y in s[1]..s[1] + s[3] {
                let at = cell(s[0] as usize, y as usize);
                self.c.refs[l][at..at + s[2] as usize].fill(refs[l])
            }
            self.fill_vector(l, s, vectors[l])
        }
        self.parts[self.part_count] = s;
        self.part_count += 1
    }

    fn spatial_motion(&self) -> ([i8; 2], [Vector; 2]) {
        let mut refs = [-1i8; 2];
        let mut vectors = [[0; 2]; 2];
        for l in 0..2 {
            let d = self.third(l, 0, 0, 4);
            let (a, b) = (self.c.refs[l][11], self.c.refs[l][4]);
            // Negative values become large, which leaves the smallest index.
            let r = (a as u8).min(b as u8).min(d.0 as u8) as i8;
            if r >= 0 {
                refs[l] = r;
                vectors[l] = median((a, self.c.vectors[l][11]), (b, self.c.vectors[l][4]), d, r)
            }
        }
        if refs == [-1; 2] {
            refs = [0; 2]
        }
        (refs, vectors)
    }
    fn still_vectors(refs: [i8; 2], mut v: [Vector; 2], found: Colocated) -> [Vector; 2] {
        if let Some((0, [dx, dy], _)) = found
            && (-1..=1).contains(&dx)
            && (-1..=1).contains(&dy)
        {
            for l in 0..2 {
                if refs[l] == 0 {
                    v[l] = [0; 2]
                }
            }
        }
        v
    }
    fn spatial(&mut self, mask: u8) {
        let (refs, vectors) = self.spatial_motion();
        // Blocks that did not move in the next picture do not move here.
        let still = !self.i.refs[1][0].long && refs.contains(&0) && vectors != [[0; 2]; 2];
        if mask == 15 && !still {
            self.whole(refs, vectors);
            return;
        }
        let first = &self.i.refs[1][0];
        let mut found = [None; 16];
        if still && let Some(past) = Self::beside(first, self.motion, self.sheet(), self.low()) {
            for (k, (x, y, _)) in self.units(mask).enumerate() {
                found[k] = self.colocated(&past, x, y)
            }
        }
        for (k, (_, _, s)) in self.units(mask).enumerate() {
            let v = Self::still_vectors(refs, vectors, found[k]);
            self.set(s, refs, v)
        }
    }

    fn temporal_reference(&self, own: u8, fields: bool, met: Colocated) -> (usize, Vector) {
        let Some((_, mut v, code)) = met else {
            return (0, [0; 2]);
        };
        let list = &self.i.refs[0];
        let id = code >> 2;
        let found = if !self.s.field {
            if fields {
                v[1] = v[1].wrapping_mul(2)
            }
            list.iter().position(|e| e.code >> 2 == id)
        } else {
            if !fields {
                v[1] /= 2
            }
            let side = if code & 3 == 3 { own } else { code as u8 & 3 };
            if self.mbaff {
                let i = list.iter().position(|e| e.code >> 2 == id);
                i.map(|i| i * 2 + (side != own) as usize)
            } else {
                list.iter().position(|e| e.code == id << 2 | side as u32)
            }
        };
        (found.unwrap_or(0), v)
    }
    fn temporal(&mut self, mask: u8) {
        let own = if self.mbaff {
            1 + (self.s.y % 2) as u8
        } else {
            self.i.header.side
        };
        let first = &self.i.refs[1][0];
        let past = Self::beside(first, self.motion, self.sheet(), self.low());
        let mut fields = first.pic.is_none();
        let mut met = [None; 16];
        if let Some(past) = past {
            fields |= past.0.kind[self.s.at] & FIELD != 0;
            for (k, (x, y, _)) in self.units(mask).enumerate() {
                met[k] = self.colocated(&past, x, y)
            }
        }
        for (k, (_, _, s)) in self.units(mask).enumerate() {
            let (r, v) = self.temporal_reference(own, fields, met[k]);
            let scale = self.scales[self.table()][r];
            let first = v.map(|v| ((scale * v as i32 + 128) >> 8) as i16);
            let second = [first[0].wrapping_sub(v[0]), first[1].wrapping_sub(v[1])];
            self.set(s, [r as i8, 0], [first, second])
        }
    }
}
