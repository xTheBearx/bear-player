//! Fetch, interpolate and weight motion-compensated partitions.
use super::*;
impl<P: Sample> Slice<'_, '_, P> {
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
                    data: plane,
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
