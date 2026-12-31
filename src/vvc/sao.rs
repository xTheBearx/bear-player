// Sample adaptive offset, H.266 8.8.4.
use super::{filter::*, picture::*};
wide! {
    /// Add an offset to samples in four bands of values.
    fn bands(d: &mut [u16], stride: usize, w: usize, sao: &Sao, depth: usize) {
        let mut table = [0i16; 32];
        for (i, v) in sao.offset.into_iter().enumerate() {
            table[(sao.start as usize + i) & 31] = v
        }
        let top = ((1i32 << depth) - 1) as i16;
        let shift = depth - 5;
        for row in d.chunks_mut(stride) {
            for v in &mut row[..w] {
                *v = (*v as i16 + table[(*v >> shift) as usize & 31]).clamp(0, top) as u16
            }
        }
    }
}
wide! {
    /// Add offsets depending on the neighbours in one direction. `step` is
    /// the distance to the second neighbour in the source.
    fn edges(
        d: &mut [u16],
        stride: usize,
        w: usize,
        source: (&[u16], usize, usize),
        step: usize,
        offset: &[i16; 4],
        depth: usize,
    ) {
        let (src, from, s_stride) = source;
        let top = ((1i32 << depth) - 1) as i16;
        let [a, b, c, e] = *offset;
        for (y, row) in d.chunks_mut(stride).enumerate() {
            let at = from + y * s_stride;
            let (l, m, r) = (&src[at - step..][..w], &src[at..][..w], &src[at + step..][..w]);
            for (((v, &l), &m), &r) in row[..w].iter_mut().zip(l).zip(m).zip(r) {
                let sum = (m > l) as i16 - (m < l) as i16 + (m > r) as i16 - (m < r) as i16;
                let add = (-((sum == -2) as i16) & a)
                    + (-((sum == -1) as i16) & b)
                    + (-((sum == 1) as i16) & c)
                    + (-((sum == 2) as i16) & e);
                *v = (m as i16 + add).clamp(0, top) as u16
            }
        }
    }
}
impl Frame<'_> {
    pub fn sao(&mut self, row: usize, strips: &mut Strips) {
        if !self.s.sao {
            return;
        }
        let cols = self.pic.ctbs;
        for c in 0..self.pic.planes.len() {
            let (y0, y1) = self.lines(row, c);
            let used = (0..cols).any(|x| self.side.sao[row * cols + x][c].kind == 2);
            strips.sao[c].load(&self.pic.planes[c], y0, y1, used);
            for x in 0..cols {
                self.offset(c, x, row, &strips.sao[c])
            }
        }
    }
    fn offset(&mut self, c: usize, cx: usize, cy: usize, strip: &Strip) {
        let cols = self.pic.ctbs;
        let block = cy * cols + cx;
        let sao = self.side.sao[block][c];
        let (y0, y1) = self.lines(cy, c);
        let size = (1 << self.s.ctb) >> if c > 0 { self.dx } else { 0 };
        let x0 = cx * size;
        let depth = self.s.depth;
        let p = &mut self.pic.planes[c];
        let w = size.min(p.w - x0);
        let stride = p.stride;
        let start = y0 * stride + x0;
        let end = (y1 - 1) * stride + x0 + w;
        let (sx, sy) = match sao.start {
            0 => (1, 0isize),
            1 => (0, 1),
            2 => (1, 1),
            _ => (-1, 1isize),
        };
        match sao.kind {
            0 => return,
            1 => return bands(&mut p.data[start..end], stride, w, &sao, depth),
            _ => {
                let step = sy * strip.stride as isize + sx;
                edges(
                    &mut p.data[start..end],
                    stride,
                    w,
                    (&strip.data, strip.at(x0, y0), strip.stride),
                    step as usize,
                    &sao.offset,
                    depth,
                )
            }
        }
        // Put back samples whose neighbours must not be used.
        let allowed = self.allowed_edges(cx, cy);
        let h = y1 - y0;
        let place = |v: isize, n: usize| (v >= 0) as usize + (v >= n as isize) as usize;
        let p = &mut self.pic.planes[c];
        let mut back = |x: usize, y: usize| {
            p.data[start + y * stride + x] = strip.data[strip.at(x0 + x, y0 + y)]
        };
        if allowed.iter().flatten().any(|v| !v) {
            let mut check = |x: usize, y: usize| {
                let ok = [-1, 1].into_iter().all(|k| {
                    let (i, j) = (x as isize + k * sx, y as isize + k * sy);
                    allowed[place(j, h)][place(i, w)]
                });
                if !ok {
                    back(x, y)
                }
            };
            for x in 0..w {
                check(x, 0);
                check(x, h - 1)
            }
            for y in 0..h {
                check(0, y);
                check(w - 1, y)
            }
        }
        let (dx, dy) = if c > 0 { (self.dx, self.dy) } else { (0, 0) };
        if sx != 0 {
            for x in self.bounds[0].iter().flat_map(|b| [(b >> dx) - 1, b >> dx]) {
                if (x0..x0 + w).contains(&x) {
                    (0..h).for_each(|y| back(x - x0, y))
                }
            }
        }
        if sy != 0 {
            for y in self.bounds[1].iter().flat_map(|b| [(b >> dy) - 1, b >> dy]) {
                if (y0..y1).contains(&y) {
                    (0..w).for_each(|x| back(x, y - y0))
                }
            }
        }
    }
    fn allowed_edges(&self, cx: usize, cy: usize) -> [[bool; 3]; 3] {
        let cols = self.pic.ctbs;
        let block = cy * cols + cx;
        let rows = self.pic.slice.len() / cols;
        let mut allowed = [[true; 3]; 3];
        for (j, line) in allowed.iter_mut().enumerate() {
            for (i, v) in line.iter_mut().enumerate() {
                let (x, y) = (cx + i, cy + j);
                *v = (1..=cols).contains(&x)
                    && (1..=rows).contains(&y)
                    && ((i, j) == (1, 1) || self.joined(block, (y - 1) * cols + x - 1, false))
            }
        }
        allowed
    }
}
