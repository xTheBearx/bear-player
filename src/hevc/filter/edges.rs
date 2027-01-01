//! Apply deblocking across permitted slice boundaries.

use super::deblock::{Edge, chroma};
use super::luma::luma;
use super::{BETA, Canvas, Map, Sequence, TC, unit};

struct Grid {
    c: usize,
    down: bool,
    stride: usize,
    first: usize,
    dx: usize,
    dy: usize,
    depth: usize,
}

impl Grid {
    fn new(s: &Sequence, c: usize, down: bool, (stride, first): (usize, usize)) -> Self {
        let (dx, dy) = if c == 0 { (1, 1) } else { s.sub() };
        let depth = s.depth[c.min(1)];
        Self {
            c,
            down,
            stride,
            first,
            dx,
            dy,
            depth,
        }
    }
    fn edge(&self, (x, y): (usize, usize), exact: [bool; 2], i: i32) -> Edge {
        let (across, along) = if self.down {
            (self.stride, 1)
        } else {
            (1, self.stride)
        };
        Edge {
            at: (y / self.dy - self.first) * self.stride + x / self.dx,
            across,
            along,
            tc: TC[i as usize] as i32 * (1 << (self.depth - 8)),
            max: (1i32 << self.depth) - 1,
            exact,
        }
    }
}

impl Map<'_> {
    /// Filter the edges of one direction that lie in some rows of a plane.
    /// `data` starts at row `first`, which counts samples of the plane.
    pub(super) fn edges(
        &self,
        c: usize,
        down: bool,
        data: &mut [u16],
        (stride, first): (usize, usize),
    ) {
        let rows = data.len() / stride;
        let s = self.s;
        let geometry = Grid::new(s, c, down, (stride, first));
        let (dx, dy) = (geometry.dx, geometry.dy);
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
                self.filter_edge(&geometry, (x, y), data);
            }
        }
    }

    fn filter_edge(&self, grid: &Grid, (x, y): (usize, usize), data: &mut [u16]) {
        let (c, down) = (grid.c, grid.down);
        let bs = self.strength(x, y, down);
        if bs == 0 || c > 0 && bs < 2 {
            return;
        }
        let q = self.pic.cell(x, y);
        let p = if down { q - self.pic.cols } else { q - 1 };
        let slice = self.slice(x, y);
        let qp = (self.pic.qp[q] as i32 + self.pic.qp[p] as i32 + 1) >> 1;
        let exact = [p, q].map(|i| self.pic.info[i] & Canvas::EXACT != 0);
        if c == 0 {
            let scale = 1 << (grid.depth - 8);
            let beta = BETA[(qp + slice.beta).clamp(0, 51) as usize] as i32 * scale;
            let i = (qp + 2 * (bs as i32 - 1) + slice.tc).clamp(0, 53);
            luma(data, grid.edge((x, y), exact, i), beta)
        } else {
            let qp = qp + self.p.chroma[c - 1];
            let qp = unit::chroma_qp(qp, self.s.format);
            let i = (qp + 2 + slice.tc).clamp(0, 53);
            let lines = 4 / if down { grid.dx } else { grid.dy };
            chroma(data, grid.edge((x, y), exact, i), lines)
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
