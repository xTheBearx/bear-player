//! Map a macroblock boundary onto the planes and sampling grid.
use super::super::tables::chroma_qp;
use super::pixels::edge;
use super::*;

impl<P: Sample> Filter<'_, P> {
    /// First sample and line distance of a macroblock, as `Slice::place`.
    fn place(&self, x: usize, y: usize, w: usize, h: usize) -> (usize, usize) {
        let stride = self.cols * w;
        if self.motion.kind[y * self.cols + x] & FIELD != 0 {
            ((y & !1) * h * stride + y % 2 * stride + x * w, stride * 2)
        } else {
            (y * h * stride + x * w, stride)
        }
    }
    /// Averaged quantizers of luma, Cb and Cr without the depth offset.
    fn quantizers(&self, a: usize, b: usize, rule: Rule) -> [i32; 3] {
        let q = [a, b].map(|i| self.grid.qp[i] as i32);
        let bias = self.depth.map(|d| 6 * (d as i32 - 8));
        std::array::from_fn(|p| {
            if p == 0 {
                return ((q[0] + q[1] + 1) >> 1) - bias[0];
            }
            let v = q.map(|q| chroma_qp(q, rule.chroma[p - 1], bias[0], bias[1]));
            ((v[0] + v[1] + 1) >> 1) - bias[1]
        })
    }
    pub(super) fn vertical(
        &mut self,
        x: usize,
        y: usize,
        e: usize,
        bs: Strengths,
        other: usize,
        rule: Rule,
    ) {
        if bs == [0; 4] {
            return;
        }
        let q = self.quantizers(y * self.cols + x, other, rule);
        let levels = |p: usize| (q[p] + rule.offsets[0], q[p] + rule.offsets[1]);
        let (base, step) = self.place(x, y, 16, 16);
        let (plane, start) = self.planes[self.luma].tail();
        edge(
            plane,
            (base + e * 4 - start, 1, step),
            (4, bs, false),
            (levels(0), self.depth[0]),
        );
        for p in 1..if self.format == 0 { 1 } else { 3 } {
            if self.format == 3 {
                let (plane, start) = self.planes[p].tail();
                edge(
                    plane,
                    (base + e * 4 - start, 1, step),
                    (4, bs, false),
                    (levels(p), self.depth[1]),
                );
            } else if e % 2 == 0 {
                let h = 8 * self.format;
                let (base, step) = self.place(x, y, 8, h);
                let (plane, start) = self.planes[p].tail();
                edge(
                    plane,
                    (base + e * 2 - start, 1, step),
                    (h / 4, bs, true),
                    (levels(p), self.depth[1]),
                );
            }
        }
    }
    /// `lines` selects one field of the lines around a frame macroblock.
    pub(super) fn horizontal(
        &mut self,
        (x, y): (usize, usize),
        e: usize,
        bs: Strengths,
        other: usize,
        rule: Rule,
        lines: Option<usize>,
    ) {
        if bs == [0; 4] {
            return;
        }
        let at = y * self.cols + x;
        let large = self.motion.kind[at] & LARGE != 0;
        let q = self.quantizers(at, other, rule);
        let levels = |p: usize| (q[p] + rule.offsets[0], q[p] + rule.offsets[1]);
        let shift = |(base, step): (usize, usize)| match lines {
            Some(k) => (base + k * step, step * 2),
            None => (base, step),
        };
        let (base, step) = shift(self.place(x, y, 16, 16));
        if !(large && e % 2 == 1) {
            for p in 0..if self.format == 3 { 3 } else { 1 } {
                let (plane, start) = self.planes[self.luma + p].tail();
                let depth = self.depth[(p > 0) as usize];
                edge(
                    plane,
                    (base + e * 4 * step - start, step, 1),
                    (4, bs, false),
                    (levels(p), depth),
                )
            }
        }
        if matches!(self.format, 1 | 2) && (self.format == 2 || e % 2 == 0) {
            let h = 8 * self.format;
            let (base, step) = shift(self.place(x, y, 8, h));
            let line = if self.format == 2 { e * 4 } else { e * 2 };
            for p in 1..3 {
                let (plane, start) = self.planes[p].tail();
                edge(
                    plane,
                    (base + line * step - start, step, 1),
                    (2, bs, true),
                    (levels(p), self.depth[1]),
                )
            }
        }
    }
    /// Left edge between a field and a frame macroblock pair. Every strength
    /// covers two lines of the current macroblock.
    pub(super) fn mixed_left(&mut self, x: usize, y: usize, rule: Rule) {
        let w = self.cols;
        let at = y * w + x;
        let pair = (y & !1) * w + x - 1;
        let field = self.motion.kind[at] & FIELD != 0;
        for i in 0..8 {
            // Lines 2i and 2i + 1 of a frame macroblock meet both fields, so
            // strengths alternate. Lines of a field macroblock meet the
            // upper, then the lower frame macroblock.
            let (p, row, lines) = if field {
                (pair + i / 4 * w, i % 4, [i * 2, i * 2 + 1])
            } else {
                let second = i % 2;
                let line = i / 2 * 4;
                (
                    pair + second * w,
                    (line + y % 2 * 16) / 8,
                    [line + second, line + second + 2],
                )
            };
            let own = lines[0] / 4;
            let s = if self.solid(at) || self.solid(p) {
                4
            } else if self.coded(at, 0, own) || self.coded(p, 3, row) {
                2
            } else {
                1
            };
            let q = self.quantizers(at, p, rule);
            let levels = |p: usize| (q[p] + rule.offsets[0], q[p] + rule.offsets[1]);
            let bs = [s, 0, 0, 0];
            let (base, step) = self.place(x, y, 16, 16);
            let gap = lines[1] - lines[0];
            for k in 0..if self.format == 3 { 3 } else { 1 } {
                let (plane, start) = self.planes[self.luma + k].tail();
                let depth = self.depth[(k > 0) as usize];
                let from = base + lines[0] * step - start;
                edge(
                    plane,
                    (from, 1, gap * step),
                    (2, bs, false),
                    (levels(k), depth),
                )
            }
            if self.format == 1 || self.format == 2 {
                let h = 8 * self.format;
                let (base, step) = self.place(x, y, 8, h);
                for k in 1..3 {
                    let (plane, start) = self.planes[k].tail();
                    let depth = self.depth[1];
                    let (from, gap, run) = if self.format == 2 {
                        (lines[0], gap, 2)
                    } else if field {
                        (i, 1, 1)
                    } else {
                        (i / 2 * 2 + i % 2, 1, 1)
                    };
                    edge(
                        plane,
                        (base + from * step - start, 1, gap * step),
                        (run, bs, true),
                        (levels(k), depth),
                    )
                }
            }
        }
    }
}
