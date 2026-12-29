// Order of the loop filters and what they share, H.266 8.8.
use super::{params::*, picture::*};
/// A decoded picture and all that its filters look at.
pub struct Frame<'a> {
    pub s: &'a Sequence,
    pub p: &'a Parameters,
    pub curve: Option<&'a Curve>,
    pub pic: &'a mut Canvas,
    pub side: &'a Side,
    /// Virtual boundaries across and down.
    pub bounds: &'a [Vec<usize>; 2],
    /// Subpicture of every tree block, if there are several.
    pub parts: &'a [u16],
    pub dx: usize,
    pub dy: usize,
}
use super::aps::Curve;
/// Lines of a plane before a filter changes them, with a margin all around.
#[derive(Default)]
pub struct Strip {
    pub data: Vec<u16>,
    pub stride: usize,
    pub margin: usize,
    /// First line inside.
    pub top: usize,
    /// Last lines of the row before.
    above: Vec<u16>,
}
impl Strip {
    pub fn new(margin: usize) -> Self {
        Self {
            margin,
            ..Self::default()
        }
    }
    /// Take the lines from `top` to `end`. All rows pass in order; `used`
    /// tells whether this one is read.
    pub fn load(&mut self, p: &Plane, top: usize, end: usize, used: bool) {
        let m = self.margin;
        self.stride = p.w + 2 * m;
        self.top = top;
        let line = |y: usize| &p.data[y * p.stride..][..p.w];
        if used {
            self.data.resize(self.stride * (end - top + 2 * m), 0);
            for (i, out) in self.data.chunks_exact_mut(self.stride).enumerate() {
                let from = if i >= m || top == 0 {
                    line((i.max(m) - m + top).min(p.h - 1))
                } else {
                    &self.above[i * p.w..][..p.w]
                };
                out[m..m + p.w].copy_from_slice(from);
                out[..m].fill(from[0]);
                out[m + p.w..].fill(from[p.w - 1])
            }
        }
        self.above.clear();
        for i in 0..m {
            self.above
                .extend_from_slice(line((end + i).saturating_sub(m)))
        }
    }
    /// Place of a sample of the plane.
    #[inline(always)]
    pub fn at(&self, x: usize, y: usize) -> usize {
        (y - self.top + self.margin) * self.stride + x + self.margin
    }
}
/// Room that filters keep between rows.
pub struct Strips {
    pub sao: [Strip; 3],
    pub alf: [Strip; 3],
    pub patch: Vec<u16>,
}
impl Default for Strips {
    fn default() -> Self {
        Self {
            sao: std::array::from_fn(|_| Strip::new(1)),
            alf: std::array::from_fn(|_| Strip::new(4)),
            patch: vec![],
        }
    }
}
impl Frame<'_> {
    /// Whether a filter may use samples of another tree block. Both sides
    /// must permit it to deblock an edge.
    pub fn joined(&self, a: usize, b: usize, both: bool) -> bool {
        let slices = &self.pic.slice;
        if slices[b] == Canvas::NONE {
            return false;
        }
        if slices[a] != slices[b] && !self.p.across_slices
            || self.side.tile[a] != self.side.tile[b] && !self.p.across_tiles
        {
            return false;
        }
        if self.parts.is_empty() || self.parts[a] == self.parts[b] {
            return true;
        }
        let across = |i: usize| {
            self.s
                .subpictures
                .get(self.parts[i] as usize)
                .is_none_or(|p| p.across)
        };
        across(a) && (!both || across(b))
    }
    /// Lines of a row of tree blocks in a plane.
    pub fn lines(&self, row: usize, c: usize) -> (usize, usize) {
        let size = (1 << self.s.ctb) >> if c > 0 { self.dy } else { 0 };
        let h = self.pic.planes[c].h;
        ((row * size).min(h), ((row + 1) * size).min(h))
    }
    pub fn run(&mut self, strips: &mut Strips) {
        let rows = self.pic.slice.len() / self.pic.ctbs;
        // A stage waits until the lines below its row are ready.
        for i in 0..rows + 2 {
            if i < rows {
                self.unmap(i);
                self.deblock(i, false);
                self.deblock(i, true)
            }
            if (1..=rows).contains(&i) {
                self.sao(i - 1, strips)
            }
            if i >= 2 {
                self.alf(i - 2, strips)
            }
        }
    }
    /// Return luma to its own range of values.
    fn unmap(&mut self, row: usize) {
        let Some(curve) = self.curve else {
            return;
        };
        let (y0, y1) = self.lines(row, 0);
        let size = 1 << self.s.ctb;
        let map = &curve.inverse[..];
        for x in 0..self.pic.ctbs {
            let slice = self.pic.slice[row * self.pic.ctbs + x];
            if slice == Canvas::NONE || !self.pic.slices[slice as usize].mapped {
                continue;
            }
            let p = &mut self.pic.planes[0];
            for y in y0..y1 {
                let end = ((x + 1) * size).min(p.w);
                for v in &mut p.data[y * p.stride + x * size..y * p.stride + end] {
                    *v = map[*v as usize]
                }
            }
        }
    }
}
