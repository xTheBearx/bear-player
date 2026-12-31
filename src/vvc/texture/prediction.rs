//! Intra prediction of luma and chroma with available neighbours.
use super::*;
impl Worker<'_> {
    pub(super) fn predict_luma(&mut self, u: &Cu, p: &Piece) {
        let [x, y, w, h] = p.area;
        let stripes = u.stripes != Stripes::None;
        let wide = w.max(4);
        if w < 4 && x % 4 != 0 {
            // Predicted together with the first narrow stripe.
            return;
        }
        let around = if stripes {
            (u.w + wide, u.h + h)
        } else {
            (2 * w, 2 * h)
        };
        let mut b = self.border(0, [x, y, wide, h], around, u.line);
        let plane = &mut self.pic.planes[0];
        let out = &mut plane.data[y * plane.stride + x..];
        let depth = self.s.depth;
        if let Some(m) = u.matrix {
            return matrix(&b, (w, h), m, depth, out, plane.stride);
        }
        let mode = if stripes {
            widen(u.mode, u.unit.w as usize, u.unit.h as usize)
        } else {
            widen(u.mode, w.ilog2() as usize, h.ilog2() as usize)
        };
        let shape = Shape {
            w: wide,
            h,
            mode,
            luma: true,
            part: stripes,
            delta: u.delta[0].is_some(),
            depth,
        };
        predict(&mut b, &shape, out, plane.stride)
    }
    pub(super) fn predict_chroma(&mut self, u: &Cu, c: usize, area: [usize; 4]) {
        let [x, y, w, h] = area;
        if u.chroma >= LINEAR {
            return self.predict_linear(u.chroma - LINEAR, c, area);
        }
        let mut b = self.border(c, area, (2 * w, 2 * h), 0);
        let plane = &mut self.pic.planes[c];
        let out = &mut plane.data[y * plane.stride + x..];
        let depth = self.s.depth;
        if u.chroma_matrix
            && let Some(m) = u.matrix
        {
            return matrix(&b, (w, h), m, depth, out, plane.stride);
        }
        let shape = Shape {
            w,
            h,
            mode: widen(u.chroma, w.ilog2() as usize, h.ilog2() as usize),
            luma: false,
            part: false,
            delta: u.delta[1].is_some(),
            depth,
        };
        predict(&mut b, &shape, out, plane.stride)
    }
    /// Collect neighbouring samples and replace those that are missing.
    pub fn border(
        &self,
        c: usize,
        [x, y, _, _]: [usize; 4],
        (rw, rh): (usize, usize),
        line: usize,
    ) -> Border {
        let (dx, dy) = if c == 0 { (0, 0) } else { (self.dx, self.dy) };
        let tree = (c > 0) as usize;
        let (cw, ch) = (4 >> dx, 4 >> dy);
        let p = &self.pic.planes[c];
        // From the bottom of the left column to the corner and on to the right.
        let mut all = [0u16; 400];
        let mut missing = [(0usize, 0usize); 72];
        let mut gaps = 0;
        let corner = rh + line;
        let open = |x: usize, y: usize| self.open((x << dx) as isize, (y << dy) as isize, tree);
        let mut gap = |a: usize, b: usize| {
            if gaps > 0 && missing[gaps - 1].1 == a {
                missing[gaps - 1].1 = b
            } else {
                missing[gaps] = (a, b);
                gaps += 1
            }
        };
        let mut end = y + rh;
        while end > y {
            let start = ((end - 1) / ch * ch).max(y);
            let at = y + rh - end;
            if x > 0 && open(x - 1, start) {
                for (i, v) in all[at..at + end - start].iter_mut().enumerate() {
                    *v = p.data[(end - 1 - i) * p.stride + x - 1 - line]
                }
            } else {
                gap(at, at + end - start)
            }
            end = start
        }
        if x > 0 && y > 0 && open(x - 1, y - 1) {
            for i in 0..=line {
                all[rh + i] = p.data[(y - 1 - i) * p.stride + x - 1 - line];
                all[corner + i] = p.data[(y - 1 - line) * p.stride + x - 1 - line + i]
            }
        } else {
            gap(rh, corner + line + 1)
        }
        let first = corner + line + 1;
        let mut start = x;
        while start < x + rw {
            let end = (start / cw * cw + cw).min(x + rw);
            let at = first + start - x;
            if y > 0 && open(start, y - 1) {
                let row = (y - 1 - line) * p.stride;
                all[at..at + end - start].copy_from_slice(&p.data[row + start..row + end])
            } else {
                gap(at, at + end - start)
            }
            start = end
        }
        let total = first + rw;
        for (i, &(a, b)) in missing[..gaps].iter().enumerate() {
            let v = if a > 0 {
                all[a - 1]
            } else if b < total {
                all[b]
            } else {
                1 << (self.s.depth - 1)
            };
            debug_assert!(i == 0 || a > 0);
            all[a..b].fill(v)
        }
        let mut b = Border {
            line,
            ..Default::default()
        };
        for (d, s) in b.left.iter_mut().zip(all[..=corner].iter().rev()) {
            *d = *s
        }
        let n = total - corner;
        b.top[..n].copy_from_slice(&all[corner..total]);
        let (last, far) = (all[0], all[total - 1]);
        b.left[corner + 1..].fill(last);
        b.top[n..].fill(far);
        b
    }
    fn linear_extent(
        &self,
        kind: i32,
        (lx, ly, w, h): (usize, usize, usize, usize),
        (left, top): (bool, bool),
    ) -> (usize, usize) {
        let (dx, dy) = (self.dx, self.dy);
        // How many samples follow past the corner of the block.
        let more = |n: usize, most: usize, at: &dyn Fn(usize) -> (usize, usize)| {
            let mut count = 0;
            while count < n.min(most) {
                let (x, y) = at(n + count);
                if !self.open(x as isize, y as isize, 1) {
                    break;
                }
                count += 1
            }
            count
        };
        let above = match kind {
            _ if !top => 0,
            0 => w,
            2 => w + more(w, h, &|i| (lx + (i << dx), ly - 1)),
            _ => 0,
        };
        let beside = match kind {
            _ if !left => 0,
            0 => h,
            1 => h + more(h, w, &|i| (lx - 1, ly + (i << dy))),
            _ => 0,
        };
        (above, beside)
    }
    /// Chroma as a linear function of luma, H.266 8.4.5.2.14.
    fn predict_linear(&mut self, kind: i32, c: usize, [x, y, w, h]: [usize; 4]) {
        let (dx, dy) = (self.dx, self.dy);
        let (lx, ly) = (x << dx, y << dy);
        let left = self.open(lx as isize - 1, ly as isize, 1);
        let top = self.open(lx as isize, ly as isize - 1, 1);
        let both = kind == 0;
        let (above, beside) = self.linear_extent(kind, (lx, ly, w, h), (left, top));
        let luma = &self.pic.planes[0];
        let at = |sx: isize, sy: isize| {
            // Samples that are missing repeat the first column or row.
            let sx = if left { sx } else { sx.max(0) };
            let sy = if top { sy } else { sy.max(0) };
            let (sx, sy) = (lx as isize + sx, ly as isize + sy);
            luma.data[sy as usize * luma.stride + sx as usize] as i32
        };
        let on_row = self.s.collocated[1];
        // Luma at the place of a chroma sample.
        let down = |i: isize, j: isize| {
            let (sx, sy) = (i << dx, j << dy);
            let row = |sy: isize| at(sx - 1, sy) + 2 * at(sx, sy) + at(sx + 1, sy);
            if dx == 0 && dy == 0 {
                at(sx, sy)
            } else if dy == 0 {
                (row(sy) + 2) >> 2
            } else if on_row {
                (at(sx, sy - 1) + row(sy) + 2 * at(sx, sy) + at(sx, sy + 1) + 4) >> 3
            } else {
                (row(sy) + row(sy + 1) + 4) >> 3
            }
        };
        let plane = &self.pic.planes[c];
        let mut pairs = [[0; 2]; 4];
        let mut n = 0;
        let one = !(top && left && both) as usize;
        let edge = ly & ((1 << self.s.ctb) - 1) == 0;
        for (count, across) in [(above, true), (beside, false)] {
            let (first, step) = (count >> (2 + one), (count >> (1 + one)).max(1));
            for i in 0..count.min((1 + one) << 1) {
                let i = first + i * step;
                pairs[n] = if across {
                    // One line of the tree block above is enough.
                    let v = if dx == 0 && dy == 0 {
                        at(i as isize, -1)
                    } else if dy == 0 || edge {
                        let sx = (i << dx) as isize;
                        (at(sx - 1, -1) + 2 * at(sx, -1) + at(sx + 1, -1) + 2) >> 2
                    } else {
                        down(i as isize, -1)
                    };
                    [v, plane.data[(y - 1) * plane.stride + x + i] as i32]
                } else {
                    [
                        down(-1, i as isize),
                        plane.data[(y + i) * plane.stride + x - 1] as i32,
                    ]
                };
                n += 1
            }
        }
        let [a, k, b] = if n == 0 {
            [0, 0, 1 << (self.s.depth - 1)]
        } else {
            fit(&pairs[..n])
        };
        let most = (1 << self.s.depth) - 1;
        let mut out = [0u16; 64 * 64];
        for (j, row) in out.chunks_exact_mut(w).take(h).enumerate() {
            for (i, v) in row.iter_mut().enumerate() {
                *v = (((down(i as isize, j as isize) * a) >> k) + b).clamp(0, most) as u16
            }
        }
        let plane = &mut self.pic.planes[c];
        for (row, d) in out
            .chunks_exact(w)
            .zip(plane.data[y * plane.stride + x..].chunks_mut(plane.stride))
            .take(h)
        {
            d[..w].copy_from_slice(row)
        }
    }
}
