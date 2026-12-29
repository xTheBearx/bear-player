// Motion vector prediction, direct modes and motion compensation,
// ITU-T H.264 sections 8.4.1 and 8.4.2.
use super::{
    frame::*,
    inter,
    sample::Sample,
    slice::{Mix, Ref, Slice, cell},
};

/// Motion of the first picture of list 1, and whether it is a field pair.
type Beside<'a> = Option<(Past<'a>, bool)>;
/// Colocated block: reference index, vector and picture code.
type Colocated = Option<(i8, Vector, u32)>;

impl<P: Sample> Slice<'_, '_, P> {
    /// Entry of a reference list as used by the current macroblock. Field
    /// macroblocks of a frame address the fields of every entry.
    #[inline(always)]
    fn picture(&self, l: usize, r: i8) -> (usize, u8) {
        if self.mbaff && self.s.field {
            let own = (self.s.y % 2) as i8;
            (r as usize / 2, 1 << (own ^ (r & 1)))
        } else {
            let r = r as usize;
            (r, self.i.refs[l][r].side)
        }
    }
    /// Index of the tables for frame, top field and bottom field blocks.
    fn table(&self) -> usize {
        if self.mbaff && self.s.field {
            1 + self.s.y % 2
        } else {
            0
        }
    }
    /// Precompute temporal scale factors and implicit weights.
    pub fn distances(&mut self) {
        let h = self.i.header;
        let order = |poc: [i32; 2], side: u8| match side {
            1 => poc[0],
            2 => poc[1],
            _ => poc[0].min(poc[1]),
        };
        let modes = if self.mbaff { 3 } else { 1 };
        if self.i.pps.bipred == 2 {
            self.implicit = vec![[[32; 32]; 32]; modes]
        }
        for mode in 0..modes {
            let lists: [Vec<(i32, bool)>; 2] = std::array::from_fn(|l| {
                let list = &self.i.refs[l];
                if mode == 0 {
                    return list
                        .iter()
                        .map(|r| (order(r.poc, r.side), r.long))
                        .collect();
                }
                list.iter()
                    .flat_map(|r| {
                        let own = mode - 1;
                        [(r.poc[own], r.long), (r.poc[1 - own], r.long)]
                    })
                    .collect()
            });
            let now = if mode == 0 {
                order(self.i.poc, h.side)
            } else {
                self.i.poc[mode - 1]
            };
            let clip = |a: i32, b: i32| a.wrapping_sub(b).clamp(-128, 127);
            let factor = |a: i32, b: i32| {
                let (tb, td) = (clip(now, a), clip(b, a));
                let tx = (16384 + (td / 2).abs()) / td;
                ((tb * tx + 32) >> 6).clamp(-1024, 1023)
            };
            for (i, &(a, long)) in lists[0].iter().enumerate().take(32) {
                if let Some(&(b, _)) = lists[1].first()
                    && !long
                    && a != b
                {
                    self.scales[mode][i] = factor(a, b)
                }
                if self.i.pps.bipred != 2 {
                    continue;
                }
                for (j, &(b, other)) in lists[1].iter().enumerate().take(32) {
                    if !long && !other && a != b {
                        let w = factor(a, b) >> 2;
                        if (-64..=128).contains(&w) {
                            self.implicit[mode][i][j] = w as i16
                        }
                    }
                }
            }
        }
    }
    /// Reference and vector of a block in a neighbouring macroblock.
    fn outer(&self, l: usize, mb: usize, x: usize, y: usize) -> (i8, Vector) {
        let r = self.motion.refs[l][mb][y / 2 * 2 + x / 2];
        if r < 0 {
            return (-1, [0; 2]);
        }
        let mut v = self.motion.vectors[l][mb][y * 4 + x];
        if self.mbaff {
            let far = self.motion.kind[mb] & FIELD != 0;
            if far && !self.s.field {
                v[1] = v[1].wrapping_mul(2);
                return (r >> 1, v);
            }
            if !far && self.s.field {
                v[1] /= 2;
                return (r * 2, v);
            }
        }
        (r, v)
    }
    /// Load the motion around the macroblock for the first `lists` lists.
    pub fn borders(&mut self, lists: usize) {
        let s = self.s;
        for l in 0..lists {
            let set = |c: &mut super::slice::Cache, at: usize, (r, v): (i8, Vector)| {
                c.refs[l][at] = r;
                c.vectors[l][at] = v
            };
            let none = (-2, [0; 2]);
            let v = s.corner.map_or(none, |m| self.outer(l, m, 3, s.corner_row));
            set(&mut self.c, 3, v);
            let v = s.right.map_or(none, |m| self.outer(l, m, 0, 3));
            set(&mut self.c, 8, v);
            for x in 0..4 {
                let v = s.top.map_or(none, |m| self.outer(l, m, x, 3));
                set(&mut self.c, 4 + x, v)
            }
            for y in 0..4 {
                let v = s.left.map_or(none, |m| {
                    let (i, row) = s.beside(y, 4);
                    self.outer(l, m[i], 3, row)
                });
                set(&mut self.c, cell(0, y) - 1, v)
            }
            if !self.i.pps.cabac || self.kind & SKIP != 0 {
                continue;
            }
            let grid = &self.grid.diffs[l];
            let load = |mb: usize, x: usize, y: usize| {
                let mut d = grid[mb][y * 4 + x];
                if self.mbaff {
                    let far = self.motion.kind[mb] & FIELD != 0;
                    if far && !s.field {
                        d[1] = d[1].saturating_mul(2)
                    } else if !far && s.field {
                        d[1] /= 2
                    }
                }
                d
            };
            for x in 0..4 {
                self.c.diffs[l][4 + x] = s.top.map_or([0; 2], |m| load(m, x, 3))
            }
            for y in 0..4 {
                self.c.diffs[l][cell(0, y) - 1] = s.left.map_or([0; 2], |m| {
                    let (i, row) = s.beside(y, 4);
                    load(m[i], 3, row)
                })
            }
        }
    }
    /// Store the motion of the macroblock for later neighbours.
    pub fn keep(&mut self, lists: usize) {
        let at = self.s.at;
        self.motion.kind[at] = self.kind;
        for l in 0..lists {
            let c = &self.c;
            self.motion.refs[l][at] =
                [cell(0, 0), cell(2, 0), cell(0, 2), cell(2, 2)].map(|i| c.refs[l][i]);
            let out = &mut self.motion.vectors[l][at];
            for y in 0..4 {
                out[y * 4..y * 4 + 4].copy_from_slice(&c.vectors[l][cell(0, y)..cell(4, y)])
            }
            if self.i.pps.cabac && self.kind & SKIP == 0 {
                let out = &mut self.grid.diffs[l][at];
                for y in 0..4 {
                    out[y * 4..y * 4 + 4].copy_from_slice(&c.diffs[l][cell(0, y)..cell(4, y)])
                }
            }
        }
        if lists == 1 {
            self.motion.refs[1][at] = [-1; 4]
        }
    }
    /// Third neighbour of a partition: above right, else above left.
    fn third(&self, l: usize, x: usize, y: usize, w: usize) -> (i8, Vector) {
        let c = &self.c;
        let at = cell(x, y);
        if y == 0 || x + w < 4 && (y % 2 == 0 || x + w != 2) {
            let i = at - 8 + w;
            if c.refs[l][i] != -2 {
                return (c.refs[l][i], c.vectors[l][i]);
            }
        }
        if x == 0 && y > 0 && self.s.mix != Mix::Same {
            // The sample above left belongs to the other field or frame.
            if let Some(m) = self.s.left {
                let line = 4 * y - 1;
                let (i, line) = match self.s.mix {
                    Mix::BesideField => (1, (line + self.s.y % 2 * 16) / 2),
                    _ => (line / 8, line * 2 % 16),
                };
                return self.outer(l, m[i], 3, line / 4);
            }
        }
        (c.refs[l][at - 9], c.vectors[l][at - 9])
    }
    /// Predicted vector of a partition. Shapes 1 and 2 are 16x8 and 8x16.
    pub fn predict(&self, l: usize, [x, y, w, _]: [u8; 4], shape: usize, r: i8) -> Vector {
        let (x, y, w) = (x as usize, y as usize, w as usize);
        let c = &self.c;
        let at = cell(x, y);
        let a = (c.refs[l][at - 1], c.vectors[l][at - 1]);
        let b = (c.refs[l][at - 8], c.vectors[l][at - 8]);
        match shape {
            1 if y == 0 && b.0 == r => return b.1,
            1 if y > 0 && a.0 == r => return a.1,
            2 if x == 0 && a.0 == r => return a.1,
            _ => (),
        }
        let d = self.third(l, x, y, w);
        if shape == 2 && x > 0 && d.0 == r {
            return d.1;
        }
        median(a, b, d, r)
    }
    /// Motion of a skipped P macroblock.
    pub fn skip_vector(&mut self) {
        let c = &self.c;
        let (a, b) = (c.refs[0][11], c.refs[0][4]);
        let still = |i: usize| c.refs[0][i] == 0 && c.vectors[0][i] == [0; 2];
        let v = if a == -2 || b == -2 || still(11) || still(4) {
            [0; 2]
        } else {
            self.predict(0, [0, 0, 4, 4], 0, 0)
        };
        self.whole([0, -1], [v, [0; 2]])
    }
    /// One motion for the whole macroblock.
    fn whole(&mut self, refs: [i8; 2], vectors: [Vector; 2]) {
        for l in 0..2 {
            for y in 0..4 {
                self.c.refs[l][cell(0, y)..cell(4, y)].fill(refs[l]);
                self.c.vectors[l][cell(0, y)..cell(4, y)].fill(vectors[l])
            }
        }
        self.parts[0] = [0, 0, 4, 4];
        self.part_count = 1
    }
    /// Block of the first list 1 picture at the same place, section 8.4.1.2.1.
    fn colocated(&self, (motion, paired): &(Past, bool), x: usize, y: usize) -> Colocated {
        let first = &self.i.refs[1][0];
        let paired = *paired;
        let s = &self.s;
        let w = self.cols;
        let fields = motion.kind[s.at] & FIELD != 0;
        let base = s.y & !1;
        let (row, y) = match (s.field, fields) {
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
        };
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
            let side = 1 << (row % 2 ^ (r as usize & 1));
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
    fn spatial(&mut self, mask: u8) {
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
            let mut v = vectors;
            if let Some((0, [dx, dy], _)) = found[k]
                && (-1..=1).contains(&dx)
                && (-1..=1).contains(&dy)
            {
                for l in 0..2 {
                    if refs[l] == 0 {
                        v[l] = [0; 2]
                    }
                }
            }
            self.set(s, refs, v)
        }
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
            let mut r = 0;
            let mut v = [0; 2];
            if let Some((_, vector, code)) = met[k] {
                v = vector;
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
                r = found.unwrap_or(0)
            }
            let scale = self.scales[self.table()][r];
            let first = v.map(|v| ((scale * v as i32 + 128) >> 8) as i16);
            let second = [first[0].wrapping_sub(v[0]), first[1].wrapping_sub(v[1])];
            self.set(s, [r as i8, 0], [first, second])
        }
    }
    /// Predict all partitions and write them to the picture.
    pub fn compensate(&mut self) {
        let luma = self.luma_plane();
        let mut first = [P::default(); 256];
        let mut second = [P::default(); 256];
        let planes = if self.format == 0 { 1 } else { 3 };
        let (cw, ch) = self.chroma_size();
        for i in 0..self.part_count {
            let [x, y, w, h] = self.parts[i].map(|v| v as usize);
            let at = cell(x, y);
            let refs = [self.c.refs[0][at], self.c.refs[1][at]];
            let vectors = [self.c.vectors[0][at], self.c.vectors[1][at]];
            for l in 0..2 {
                if refs[l] >= 0 {
                    self.await_lines(l, refs[l], vectors[l][1] as i32, (y + h) * 4)
                }
            }
            for p in 0..planes {
                let full = p == 0 || self.format == 3;
                // Position and size of the partition in this plane.
                let (px, py, pw, ph) = if full {
                    (x * 4, y * 4, w * 4, h * 4)
                } else {
                    (x * 2, y * ch / 4, w * 2, h * ch / 4)
                };
                let (mw, mh) = if full { (16, 16) } else { (cw, ch) };
                let mut have = false;
                for l in 0..2 {
                    if refs[l] >= 0 {
                        let out = if have { &mut second } else { &mut first };
                        self.fetch(
                            luma + p,
                            full,
                            (l, refs[l], vectors[l]),
                            (px, py, pw, ph),
                            (mw, mh),
                            out,
                        );
                        have = true
                    }
                }
                self.weigh(p, refs, (pw, ph), &mut first, &second);
                let (base, step) = self.place(luma + p, mw, mh);
                let at = base + py * step + px;
                let out = &mut self.planes[luma + p][at..];
                for (o, s) in out.chunks_mut(step).zip(first.as_chunks::<16>().0).take(ph) {
                    // Constant sizes compile to single moves.
                    match pw {
                        16 => o[..16].copy_from_slice(&s[..16]),
                        8 => o[..8].copy_from_slice(&s[..8]),
                        4 => o[..4].copy_from_slice(&s[..4]),
                        _ => o[..2].copy_from_slice(&s[..2]),
                    }
                }
            }
        }
    }
    /// Wait for the lines of a reference that a partition ending at line
    /// `end` of the macroblock needs.
    fn await_lines(&self, l: usize, r: i8, dy: i32, end: usize) {
        let (i, side) = self.picture(l, r);
        let Some(pic) = &self.i.refs[l][i].pic else {
            return;
        };
        let height = self.i.sps.rows * 16;
        // The filters reach three lines further, chroma fields a bit more.
        let low = |row: usize| (row * 16 + end) as i32 + (dy >> 2) + 6;
        let last = if side == 3 {
            low(self.s.y)
        } else {
            low(self.s.y / 2) * 2
        };
        pic.lines.wait(last.clamp(1, height as i32) as usize)
    }
    #[inline(always)]
    fn fetch(
        &self,
        p: usize,
        full: bool,
        (l, r, v): (usize, i8, Vector),
        (px, py, pw, ph): (usize, usize, usize, usize),
        (mw, mh): (usize, usize),
        out: &mut inter::Block<P>,
    ) {
        let (i, side) = self.picture(l, r);
        let e = &self.i.refs[l][i];
        let plane = match &e.pic {
            Some(f) => P::planes(&f.samples)[p].ready(),
            None => self.planes[p].all(),
        };
        let stride = self.cols * mw;
        let rows = self.i.sps.rows * mh;
        let (source, row) = if side == 3 {
            (
                inter::Source {
                    data: &plane[..],
                    stride,
                    w: stride,
                    h: rows,
                },
                self.s.y * mh,
            )
        } else {
            (
                inter::Source {
                    data: &plane[(side == 2) as usize * stride..],
                    stride: stride * 2,
                    w: stride,
                    h: rows / 2,
                },
                self.s.y / 2 * mh,
            )
        };
        let (x, y) = ((self.s.x * mw + px) as i32, (row + py) as i32);
        let (dx, mut dy) = (v[0] as i32, v[1] as i32);
        if full {
            let max = self.max[(p > 0 && self.format == 3) as usize];
            inter::luma(&source, x * 4 + dx, y * 4 + dy, (pw, ph), out, max);
            return;
        }
        if self.format == 1 {
            if side != 3 {
                // Chroma lines of opposite fields lie a quarter line apart.
                let own = if self.mbaff {
                    1 + (self.s.y % 2) as u8
                } else {
                    self.i.header.side
                };
                dy += 2 * (own as i32 - side as i32)
            }
        } else {
            // Only the horizontal direction is subsampled.
            dy *= 2
        }
        inter::chroma(&source, x * 8 + dx, y * 8 + dy, (pw, ph), out)
    }
    /// Combine or weigh the predictions of a partition.
    #[inline(always)]
    fn weigh(
        &self,
        p: usize,
        refs: [i8; 2],
        size: (usize, usize),
        first: &mut inter::Block<P>,
        second: &inter::Block<P>,
    ) {
        let h = self.i.header;
        let max = self.max[(p > 0) as usize];
        let two = refs[0] >= 0 && refs[1] >= 0;
        let field = (self.mbaff && self.s.field) as i8;
        if let Some(table) = &h.weights {
            let shift = h.shift[(p > 0) as usize];
            let extra = self.i.sps.depth[(p > 0) as usize] as u32 - 8;
            let get = |l: usize| {
                let (w, o) = table[l][(refs[l] >> field) as usize][p];
                (w as i32, (o as i32) << extra)
            };
            if two {
                let ((a, x), (b, y)) = (get(0), get(1));
                let offset = (x + y + 1) >> 1;
                if (a, b, offset) == (1 << shift, 1 << shift, 0) {
                    return inter::both(first, second, size.0, size.1);
                }
                inter::double(first, second, size, (a, b, shift, offset), max);
            } else {
                let (w, o) = get((refs[0] < 0) as usize);
                if (w, o) != (1 << shift, 0) {
                    inter::single(first, size, (w, shift, o), max)
                }
            }
        } else if two {
            if let Some(table) = self.implicit.get(self.table()) {
                let w = table[refs[0] as usize][refs[1] as usize] as i32;
                if w != 32 {
                    return inter::double(first, second, size, (64 - w, w, 5, 0), max);
                }
            }
            inter::both(first, second, size.0, size.1)
        }
    }
}
/// Median prediction, section 8.4.1.3.
fn median(a: (i8, Vector), b: (i8, Vector), c: (i8, Vector), r: i8) -> Vector {
    let same = [a.0 == r, b.0 == r, c.0 == r];
    match same {
        [true, false, false] => return a.1,
        [false, true, false] => return b.1,
        [false, false, true] => return c.1,
        _ => (),
    }
    if b.0 == -2 && c.0 == -2 && a.0 != -2 {
        return a.1;
    }
    std::array::from_fn(|i| {
        let (a, b, c) = (a.1[i], b.1[i], c.1[i]);
        a.min(b).max(a.max(b).min(c))
    })
}
