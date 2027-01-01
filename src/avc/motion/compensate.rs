//! Fetch, interpolate and weight motion-compensated partitions.
use super::*;
type Weights = [[super::super::header::Weight; 32]; 2];

struct Region {
    plane: usize,
    full: bool,
    pos: (usize, usize),
    size: (usize, usize),
    block: (usize, usize),
}
type Predictions<'a, P> = (&'a mut inter::Block<P>, &'a inter::Block<P>);
impl<P: Sample> Slice<'_, '_, P> {
    /// Predict all partitions and write them to the picture.
    pub fn compensate(&mut self) {
        let mut first = [P::default(); 256];
        let mut second = [P::default(); 256];
        let planes = if self.format == 0 { 1 } else { 3 };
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
                let region = self.region(p, [x, y, w, h]);
                self.predict_region(&region, refs, vectors, (&mut first, &mut second));
                self.weigh(p, refs, region.size, (&mut first, &second));
                self.store_prediction(&region, &first);
            }
        }
    }
    fn region(&self, p: usize, [x, y, w, h]: [usize; 4]) -> Region {
        let (cw, ch) = self.chroma_size();
        let full = p == 0 || self.format == 3;
        // Position and size of the partition in this plane.
        let (px, py, pw, ph) = if full {
            (x * 4, y * 4, w * 4, h * 4)
        } else {
            (x * 2, y * ch / 4, w * 2, h * ch / 4)
        };
        let (mw, mh) = if full { (16, 16) } else { (cw, ch) };
        Region {
            plane: self.luma_plane() + p,
            full,
            pos: (px, py),
            size: (pw, ph),
            block: (mw, mh),
        }
    }
    fn predict_region(
        &self,
        region: &Region,
        refs: [i8; 2],
        vectors: [Vector; 2],
        buffers: (&mut inter::Block<P>, &mut inter::Block<P>),
    ) {
        let (first, second) = buffers;
        let mut have = false;
        for l in 0..2 {
            if refs[l] >= 0 {
                let out = if have { &mut *second } else { &mut *first };
                self.fetch(region, (l, refs[l], vectors[l]), out);
                have = true
            }
        }
    }
    fn store_prediction(&mut self, region: &Region, first: &inter::Block<P>) {
        let (px, py) = region.pos;
        let (pw, ph) = region.size;
        let (mw, mh) = region.block;
        let (base, step) = self.place(region.plane, mw, mh);
        let at = base + py * step + px;
        let out = &mut self.planes[region.plane][at..];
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
    fn reference_plane(
        &self,
        p: usize,
        (mw, mh): (usize, usize),
        (l, r): (usize, i8),
    ) -> (inter::Source<'_, P>, usize, u8) {
        let (i, side) = self.picture(l, r);
        let e = &self.i.refs[l][i];
        let plane = match &e.pic {
            Some(f) => P::planes(&f.samples)[p].ready(),
            None => self.planes[p].all(),
        };
        let stride = self.cols * mw;
        let rows = self.i.sps.rows * mh;

        let field = side != 3;
        let top = (side == 2) as usize * stride;
        let step = 1 + field as usize;
        let source = inter::Source {
            data: &plane[top..],
            stride: stride * step,
            w: stride,
            h: rows / step,
        };
        (source, self.s.y / step * mh, side)
    }
    #[inline(always)]
    fn fetch(&self, region: &Region, (l, r, v): (usize, i8, Vector), out: &mut inter::Block<P>) {
        let Region {
            plane: p,
            full,
            pos: (px, py),
            size,
            block: (mw, _),
        } = *region;
        let (source, row, side) = self.reference_plane(p, region.block, (l, r));
        let (x, y) = ((self.s.x * mw + px) as i32, (row + py) as i32);
        let (dx, mut dy) = (v[0] as i32, v[1] as i32);
        if full {
            let max = self.max[(p > 0 && self.format == 3) as usize];

            inter::luma(&source, (x * 4 + dx, y * 4 + dy), size, (out, max));
            return;
        }

        dy = self.chroma_dy(dy, side);
        inter::chroma(&source, (x * 8 + dx, y * 8 + dy), size, out)
    }
    fn chroma_dy(&self, mut dy: i32, side: u8) -> i32 {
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
        dy
    }
    /// Combine or weigh the predictions of a partition.
    #[inline(always)]
    fn weigh(&self, p: usize, refs: [i8; 2], size: (usize, usize), buffers: Predictions<P>) {
        let (first, second) = buffers;
        let two = refs[0] >= 0 && refs[1] >= 0;
        if let Some(table) = self.i.header.weights.as_deref() {
            self.explicit_weights((p, table), refs, size, (first, second));
        } else if two {
            let max = self.max[(p > 0) as usize];
            if let Some(table) = self.implicit.get(self.table()) {
                let w = table[refs[0] as usize][refs[1] as usize] as i32;
                if w != 32 {
                    return inter::double((first, second), size, (64 - w, w, 5, 0), max);
                }
            }
            inter::both(first, second, size.0, size.1)
        }
    }
    #[inline(always)]
    fn explicit_weights(
        &self,
        (p, table): (usize, &Weights),
        refs: [i8; 2],
        size: (usize, usize),
        (first, second): Predictions<P>,
    ) {
        let max = self.max[(p > 0) as usize];
        let field = (self.mbaff && self.s.field) as i8;
        let shift = self.i.header.shift[(p > 0) as usize];
        let extra = self.i.sps.depth[(p > 0) as usize] as u32 - 8;
        let get = |l: usize| {
            let (w, o) = table[l][(refs[l] >> field) as usize][p];
            (w as i32, (o as i32) << extra)
        };
        if refs[0] >= 0 && refs[1] >= 0 {
            let ((a, x), (b, y)) = (get(0), get(1));
            let offset = (x + y + 1) >> 1;
            if (a, b, offset) == (1 << shift, 1 << shift, 0) {
                return inter::both(first, second, size.0, size.1);
            }
            inter::double((first, second), size, (a, b, shift, offset), max);
        } else {
            let (w, o) = get((refs[0] < 0) as usize);
            if (w, o) != (1 << shift, 0) {
                inter::single(first, size, (w, shift, o), max)
            }
        }
    }
}
