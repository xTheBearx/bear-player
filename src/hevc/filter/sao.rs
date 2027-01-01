//! Sample adaptive offset for a row of HEVC coding tree blocks.
use super::*;

/// The input and output planes may start at different rows during streaming.
pub(super) struct Samples<'a> {
    source: &'a [u16],
    top: usize,
    out: &'a mut [u16],
    first: usize,
    stride: usize,
}

struct Block {
    start: (usize, usize),
    size: (usize, usize),
    depth: usize,
    lines: Range<usize>,
}

impl Block {
    fn max(&self) -> i32 {
        ((1u32 << self.depth) - 1) as i32
    }
}

impl<'a> Samples<'a> {
    pub(super) fn new(
        (source, top): (&'a [u16], usize),
        (out, first): (&'a mut [u16], usize),
        stride: usize,
    ) -> Self {
        Self {
            source,
            top,
            out,
            first,
            stride,
        }
    }

    fn band(&mut self, block: &Block, sao: Sao) {
        let (x0, y0) = block.start;
        let width = block.size.0;
        let mut table = [0i32; 32];
        for i in 0..4 {
            table[(sao.start as usize + i) % 32] = sao.offset[i] as i32
        }
        let shift = block.depth - 5;
        for y in block.lines.clone() {
            let at = (y0 + y - self.first) * self.stride + x0;
            let from = &self.source[(y0 + y - self.top) * self.stride + x0..][..width];
            for (o, &v) in self.out[at..at + width].iter_mut().zip(from) {
                *o = (v as i32 + table[(v >> shift) as usize & 31]).clamp(0, block.max()) as u16
            }
        }
    }

    fn edge(&mut self, block: &Block, sao: Sao, open: [[bool; 3]; 3]) {
        let (x0, y0) = block.start;
        let (ax, ay) = [(1, 0), (0, 1), (1, 1), (-1, 1)][sao.start as usize];
        let neighbours = Neighbours {
            size: block.size,
            delta: (ax, ay),
            open,
        };
        neighbours.ranges(block.lines.clone(), |y, a, b| {
            let from = (y0 + y - self.top) * self.stride + x0;
            let side = ay * self.stride as isize + ax;
            let mid = &self.source[from + a..from + b];
            let p = &self.source[(from + a).wrapping_add_signed(-side)..][..b - a];
            let q = &self.source[(from + a).wrapping_add_signed(side)..][..b - a];
            let to = &mut self.out[(y0 + y - self.first) * self.stride + x0 + a..][..b - a];
            edge_offset(to, mid, p, q, &sao.offset, block.max())
        });
    }

    /// Lossless blocks always retain the source samples.
    fn restore(&mut self, pic: &Canvas, (dx, dy): (usize, usize), block: &Block) {
        let w = 4 / dx;
        let (x0, y0) = block.start;
        for y in block.lines.clone() {
            let y = y0 + y;
            for x in (x0..x0 + block.size.0).step_by(w) {
                let cell = pic.cell(x * dx, y * dy);
                if pic.info[cell] & Canvas::EXACT != 0 {
                    self.out[(y - self.first) * self.stride + x..][..w]
                        .copy_from_slice(&self.source[(y - self.top) * self.stride + x..][..w])
                }
            }
        }
    }
}

impl Map<'_> {
    pub(super) fn offset(&self, c: usize, row: usize, lines: Range<usize>, mut samples: Samples) {
        let s = self.s;
        let (dx, dy) = if c == 0 { (1, 1) } else { s.sub() };
        let (w, h) = (s.w / dx, s.h / dy);
        let (sw, sh) = ((1 << s.ctb) / dx, (1 << s.ctb) / dy);
        let depth = s.depth[c.min(1)];
        let y0 = row * sh;
        let height = sh.min(h - y0);
        let lines = lines.start.max(y0) - y0..lines.end.min(y0 + height) - y0;
        for col in 0..self.pic.ctbs {
            let k = row * self.pic.ctbs + col;
            let sao = self.pic.sao[k][c];
            if sao.kind == 0 {
                continue;
            }
            let x0 = col * sw;
            let size = (sw.min(w - x0), height);
            let block = Block {
                start: (x0, y0),
                size,
                depth,
                lines: lines.clone(),
            };
            let place = (k, col, row);
            self.offset_block(&mut samples, &block, sao, place);
            if self.p.loss || s.pcm.is_some_and(|p| p.unfiltered) {
                samples.restore(self.pic, (dx, dy), &block);
            }
        }
    }

    fn offset_block(
        &self,
        samples: &mut Samples,
        block: &Block,
        sao: Sao,
        place: (usize, usize, usize),
    ) {
        let (k, col, row) = place;
        if sao.kind == 1 {
            samples.band(block, sao);
        } else {
            let open =
                std::array::from_fn(|j| std::array::from_fn(|i| self.open(k, col + i, row + j)));
            samples.edge(block, sao, open);
        }
    }
}

#[test]
fn bands_wrap_at_31_and_clip_at_ten_bit_limits_with_independent_origins() {
    let mut out = [77; 4];
    let source = [0, 0, 0, 0, 0, 31, 992, 1023];
    let block = Block {
        start: (0, 2),
        size: (4, 1),
        depth: 10,
        lines: 0..1,
    };
    let sao = Sao {
        kind: 1,
        start: 31,
        offset: [5, -4, 0, 0],
    };
    Samples::new((&source, 1), (&mut out, 2), 4).band(&block, sao);
    assert_eq!(out, [0, 27, 997, 1023]);
}
