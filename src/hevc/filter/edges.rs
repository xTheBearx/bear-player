//! Apply deblocking and sample offsets across permitted slice boundaries.

use super::*;

impl Map<'_> {
    /// Filter the edges of one direction that lie in some rows of a plane.
    /// `data` starts at row `first`, which counts samples of the plane.
    pub(super) fn edges(
        &self,
        c: usize,
        down: bool,
        data: &mut [u16],
        stride: usize,
        first: usize,
        rows: usize,
    ) {
        let s = self.s;
        let (dx, dy) = if c == 0 { (1, 1) } else { s.sub() };
        let depth = s.depth[c.min(1)];
        let max = (1i32 << depth) - 1;
        // Chroma edges lie on a grid of eight chroma samples.
        let grid = 8 * if down { dy } else { dx };
        let (step_x, step_y) = if down { (4, grid) } else { (grid, 4) };
        let top = first * dy;
        let bottom = (first + rows) * dy;
        let start = if down {
            top.next_multiple_of(grid).max(grid)
        } else {
            top
        };
        for y in (start..bottom.min(s.h)).step_by(step_y) {
            for x in (if down { 0 } else { grid }..s.w).step_by(step_x) {
                let bs = self.strength(x, y, down);
                if bs == 0 || c > 0 && bs < 2 {
                    continue;
                }
                let q = self.pic.cell(x, y);
                let p = if down { q - self.pic.cols } else { q - 1 };
                let slice = self.slice(x, y);
                let qp = (self.pic.qp[q] as i32 + self.pic.qp[p] as i32 + 1) >> 1;
                let exact = [p, q].map(|i| self.pic.info[i] & Canvas::EXACT != 0);
                let at = (y / dy - first) * stride + x / dx;
                let (a, b) = if down { (stride, 1) } else { (1, stride) };
                let scale = 1 << (depth - 8);
                let edge = |i: i32| Edge {
                    at,
                    across: a,
                    along: b,
                    tc: TC[i as usize] as i32 * scale,
                    max,
                    exact,
                };
                if c == 0 {
                    let beta = BETA[(qp + slice.beta).clamp(0, 51) as usize] as i32 * scale;
                    let i = (qp + 2 * (bs as i32 - 1) + slice.tc).clamp(0, 53);
                    luma(data, edge(i), beta)
                } else {
                    let qp = qp + self.p.chroma[c - 1];
                    let qp = unit::chroma_qp(qp, s.format);
                    let i = (qp + 2 + slice.tc).clamp(0, 53);
                    let lines = 4 / if down { dx } else { dy };
                    chroma(data, edge(i), lines)
                }
            }
        }
    }
    /// Apply sample adaptive offset to some lines of a row of tree blocks.
    /// `source` and `out` begin at the given lines of the plane.
    pub(super) fn offset(
        &self,
        c: usize,
        row: usize,
        lines: Range<usize>,
        (source, top): (&[u16], usize),
        (out, first): (&mut [u16], usize),
        stride: usize,
    ) {
        let s = self.s;
        let pic = self.pic;
        let (dx, dy) = if c == 0 { (1, 1) } else { s.sub() };
        let (w, h) = (s.w / dx, s.h / dy);
        let (sw, sh) = ((1 << s.ctb) / dx, (1 << s.ctb) / dy);
        let depth = s.depth[c.min(1)];
        let max = ((1u32 << depth) - 1) as i32;
        let y0 = row * sh;
        let height = sh.min(h - y0);
        let lines = lines.start.max(y0) - y0..lines.end.min(y0 + height) - y0;
        for col in 0..pic.ctbs {
            let k = row * pic.ctbs + col;
            let sao = pic.sao[k][c];
            if sao.kind == 0 {
                continue;
            }
            let x0 = col * sw;
            let width = sw.min(w - x0);
            if sao.kind == 1 {
                let mut table = [0i32; 32];
                for i in 0..4 {
                    table[(sao.start as usize + i) % 32] = sao.offset[i] as i32
                }
                let shift = depth - 5;
                for y in lines.clone() {
                    let at = (y0 + y - first) * stride + x0;
                    let from = &source[(y0 + y - top) * stride + x0..][..width];
                    for (o, &v) in out[at..at + width].iter_mut().zip(from) {
                        *o = (v as i32 + table[(v >> shift) as usize & 31]).clamp(0, max) as u16
                    }
                }
            } else {
                let (ax, ay) = [(1, 0), (0, 1), (1, 1), (-1, 1)][sao.start as usize];
                let (ax, ay): (isize, isize) = (ax, ay);
                // Whether the filter may look into each neighbouring block.
                let open: [[bool; 3]; 3] = std::array::from_fn(|j| {
                    std::array::from_fn(|i| self.open(k, col + i, row + j))
                });
                let mut line = |y: usize, a: usize, b: usize| {
                    let from = (y0 + y - top) * stride + x0;
                    let side = ay * stride as isize + ax;
                    let mid = &source[from + a..from + b];
                    let p = &source[(from + a).wrapping_add_signed(-side)..][..b - a];
                    let q = &source[(from + a).wrapping_add_signed(side)..][..b - a];
                    let to = &mut out[(y0 + y - first) * stride + x0 + a..][..b - a];
                    edge_offset(to, mid, p, q, &sao.offset, max)
                };
                edge_ranges(lines.clone(), (width, height), (ax, ay), open, &mut line);
            }
            if self.p.loss || s.pcm.is_some_and(|p| p.unfiltered) {
                let lines = y0 + lines.start..y0 + lines.end;
                self.restore(
                    (source, top),
                    (out, first),
                    stride,
                    (dx, dy),
                    x0..x0 + width,
                    lines,
                )
            }
        }
    }
    /// Put back samples of lossless blocks, which no filter may change.
    pub(super) fn restore(
        &self,
        (source, top): (&[u16], usize),
        (out, first): (&mut [u16], usize),
        stride: usize,
        (dx, dy): (usize, usize),
        columns: Range<usize>,
        lines: Range<usize>,
    ) {
        let w = 4 / dx;
        for y in lines {
            for x in columns.clone().step_by(w) {
                let cell = self.pic.cell(x * dx, y * dy);
                if self.pic.info[cell] & Canvas::EXACT != 0 {
                    out[(y - first) * stride + x..][..w]
                        .copy_from_slice(&source[(y - top) * stride + x..][..w])
                }
            }
        }
    }
    /// May block `k` use samples of the block one left of and above (col, row)?
    pub(super) fn open(&self, k: usize, col: usize, row: usize) -> bool {
        let pic = self.pic;
        if col == 0 || row == 0 || col > pic.ctbs || row > pic.slice.all().len() / pic.ctbs {
            return false;
        }
        let other = (row - 1) * pic.ctbs + col - 1;
        if other == k {
            return true;
        }
        if pic.tile[k] != pic.tile[other] && !self.p.tiles.as_ref().is_some_and(|t| t.across) {
            return false;
        }
        let slice = |k: usize| pic.slices.get(pic.slice.all()[k] as usize);
        let (Some(a), Some(b)) = (slice(k), slice(other)) else {
            return false;
        };
        if a.first == b.first {
            return true;
        }
        // The slice decoded later decides.
        if pic.slice.all()[k] > pic.slice.all()[other] {
            a.across
        } else {
            b.across
        }
    }
}
