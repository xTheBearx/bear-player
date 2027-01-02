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
        band_rows(self, block, sao);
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

// Dispatch once for the block. Four comparisons give independent lanes
// instead of indexing a table by each pixel. The low five bits also handle
// a run of bands that crosses from 31 back to zero.
wide! {
    fn band_rows(samples: &mut Samples, block: &Block, sao: Sao) {
        let (x0, y0) = block.start;
        let width = block.size.0;
        let shift = block.depth - 5;
        let max = block.max() as u16;
        let [a, b, c, d] = sao.offset;
        for y in block.lines.clone() {
            let at = (y0 + y - samples.first) * samples.stride + x0;
            let start = (y0 + y - samples.top) * samples.stride + x0;
            let from = &samples.source[start..][..width];
            let to = &mut samples.out[at..][..width];
            for (o, &v) in to.iter_mut().zip(from) {
                let index = (v >> shift).wrapping_sub(u16::from(sao.start)) & 31;
                let pick = |n, offset| if index == n { offset } else { 0 };
                let add = pick(0, a) | pick(1, b) | pick(2, c) | pick(3, d);
                *o = v.saturating_add_signed(add).min(max);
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

#[test]
fn band_lanes_match_scalar_for_wrapping_depths_and_unaligned_tails() {
    for depth in [8, 10, 12, 14, 16] {
        for width in [1, 7, 8, 15, 16, 17, 32, 63, 64] {
            check_bands(depth, width);
        }
    }
}

#[cfg(test)]
fn check_bands(depth: usize, width: usize) {
    let max = (1usize << depth) - 1;
    let stride = width + 5;
    let block = Block {
        start: (3, 5),
        size: (width, 3),
        depth,
        lines: 1..3,
    };
    let mut source: Vec<_> = (0..stride * 4)
        .map(|i| (((i * 29) << (depth - 5)) & max) as u16)
        .collect();
    source[stride * 2 + 3] = 0;
    source[stride * 3 + 3] = max as u16;
    for start in 0..32 {
        let sao = Sao {
            kind: 1,
            start,
            offset: [-7, 5, -4, 12],
        };
        let mut out = vec![75; stride * 3];
        let mut want = out.clone();
        reference_band(&source, &mut want, &block, sao);
        Samples::new((&source, 4), (&mut out, 5), stride).band(&block, sao);
        assert_eq!(out, want, "depth {depth}, width {width}, start {start}");
    }
}

#[cfg(test)]
fn reference_band(source: &[u16], want: &mut [u16], block: &Block, sao: Sao) {
    let (width, depth, start) = (block.size.0, block.depth, sao.start);
    let stride = width + 5;
    let max = block.max();
    let mut table = [0i32; 32];
    for (i, value) in sao.offset.iter().enumerate() {
        table[(start as usize + i) % 32] = i32::from(*value);
    }
    for y in 1..3 {
        for x in 3..3 + width {
            let v = source[(y + 1) * stride + x] as usize;
            let add = table[v >> (depth - 5)];
            want[y * stride + x] = (v as i32 + add).clamp(0, max) as u16;
        }
    }
}
