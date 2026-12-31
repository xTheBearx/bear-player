//! Map a macroblock boundary onto the planes and sampling grid.
use super::super::tables::chroma_qp;
use super::pixels::edge;
use super::*;

type Levels = [(i32, i32); 3];
fn mixed_lines(
    pair: usize,
    w: usize,
    (y, field): (usize, bool),
    i: usize,
) -> (usize, usize, [usize; 2]) {
    // Lines 2i and 2i + 1 of a frame macroblock meet both fields, so
    // strengths alternate. Lines of a field macroblock meet the
    // upper, then the lower frame macroblock.
    if field {
        (pair + i / 4 * w, i % 4, [i * 2, i * 2 + 1])
    } else {
        let second = i % 2;
        let line = i / 2 * 4;
        (
            pair + second * w,
            (line + y % 2 * 16) / 8,
            [line + second, line + second + 2],
        )
    }
}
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

    fn levels(&self, a: usize, b: usize, rule: Rule) -> Levels {
        self.quantizers(a, b, rule)
            .map(|q| (q + rule.offsets[0], q + rule.offsets[1]))
    }
    pub(super) fn vertical(
        &mut self,
        (x, y): (usize, usize),
        (e, bs): (usize, Strengths),
        other: usize,
        rule: Rule,
    ) {
        if bs == [0; 4] {
            return;
        }

        let levels = self.levels(y * self.cols + x, other, rule);
        let full = self.place(x, y, 16, 16);

        self.vertical_planes((x, y), (e, bs), full, levels)
    }
    fn vertical_planes(
        &mut self,
        (x, y): (usize, usize),
        (e, bs): (usize, Strengths),
        full: (usize, usize),
        levels: Levels,
    ) {
        let count = if self.format == 0 { 1 } else { 3 };
        for (p, &level) in levels.iter().enumerate().take(count) {
            let chroma = p > 0 && self.format != 3;
            if chroma && e % 2 == 1 {
                continue;
            }
            let h = 8 * self.format;
            let (base, step) = if chroma { self.place(x, y, 8, h) } else { full };
            let run = if chroma { h / 4 } else { 4 };
            let offset = if chroma { e * 2 } else { e * 4 };
            let plane = if p == 0 { self.luma } else { p };
            let depth = self.depth[(p > 0) as usize];
            let (plane, start) = self.planes[plane].tail();
            edge(
                plane,
                (base + offset - start, 1, step),
                (run, bs, chroma),
                (level, depth),
            )
        }
    }
    /// `lines` selects one field of the lines around a frame macroblock.
    pub(super) fn horizontal(
        &mut self,
        (x, y): (usize, usize),
        (e, bs): (usize, Strengths),
        (other, rule): (usize, Rule),
        lines: Option<usize>,
    ) {
        if bs == [0; 4] {
            return;
        }
        let at = y * self.cols + x;
        let large = self.motion.kind[at] & LARGE != 0;
        let levels = self.levels(at, other, rule);
        let shift = |(base, step): (usize, usize)| match lines {
            Some(k) => (base + k * step, step * 2),
            None => (base, step),
        };
        let (base, step) = shift(self.place(x, y, 16, 16));
        if !(large && e % 2 == 1) {
            self.horizontal_full((base, step), e, bs, levels);
        }
        if matches!(self.format, 1 | 2) && (self.format == 2 || e % 2 == 0) {
            let h = 8 * self.format;
            let (base, step) = shift(self.place(x, y, 8, h));
            self.horizontal_chroma((base, step), e, bs, levels);
        }
    }
    fn horizontal_full(
        &mut self,
        (base, step): (usize, usize),
        e: usize,
        bs: Strengths,
        levels: Levels,
    ) {
        let n = if self.format == 3 { 3 } else { 1 };
        for (p, &level) in levels.iter().enumerate().take(n) {
            let (plane, start) = self.planes[self.luma + p].tail();
            let depth = self.depth[(p > 0) as usize];
            edge(
                plane,
                (base + e * 4 * step - start, step, 1),
                (4, bs, false),
                (level, depth),
            )
        }
    }
    fn horizontal_chroma(
        &mut self,
        (base, step): (usize, usize),
        e: usize,
        bs: Strengths,
        levels: Levels,
    ) {
        let line = if self.format == 2 { e * 4 } else { e * 2 };
        for (p, &level) in levels.iter().enumerate().skip(1) {
            let (plane, start) = self.planes[p].tail();
            edge(
                plane,
                (base + line * step - start, step, 1),
                (2, bs, true),
                (level, self.depth[1]),
            )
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
            let (p, row, lines) = mixed_lines(pair, w, (y, field), i);
            let own = lines[0] / 4;
            let s = if self.solid(at) || self.solid(p) {
                4
            } else if self.coded(at, 0, own) || self.coded(p, 3, row) {
                2
            } else {
                1
            };
            let levels = self.levels(at, p, rule);
            let bs = [s, 0, 0, 0];
            self.mixed_full((x, y), lines, bs, levels);
            if self.format == 1 || self.format == 2 {
                self.mixed_chroma((x, y), (lines, i, field), bs, levels);
            }
        }
    }
    fn mixed_full(
        &mut self,
        (x, y): (usize, usize),
        lines: [usize; 2],
        bs: Strengths,
        levels: Levels,
    ) {
        let (base, step) = self.place(x, y, 16, 16);
        let gap = lines[1] - lines[0];
        let n = if self.format == 3 { 3 } else { 1 };
        for (k, &level) in levels.iter().enumerate().take(n) {
            let (plane, start) = self.planes[self.luma + k].tail();
            let depth = self.depth[(k > 0) as usize];
            let from = base + lines[0] * step - start;
            edge(plane, (from, 1, gap * step), (2, bs, false), (level, depth))
        }
    }
    fn mixed_chroma(
        &mut self,
        (x, y): (usize, usize),
        (lines, i, field): ([usize; 2], usize, bool),
        bs: Strengths,
        levels: Levels,
    ) {
        let gap = lines[1] - lines[0];
        let h = 8 * self.format;
        let (base, step) = self.place(x, y, 8, h);
        for (k, &level) in levels.iter().enumerate().skip(1) {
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
                (level, depth),
            )
        }
    }
}

#[test]
fn interleaved_frame_lines_and_sequential_field_lines_have_distinct_neighbors() {
    assert_eq!(mixed_lines(2, 8, (0, false), 0), (2, 0, [0, 2]));
    assert_eq!(mixed_lines(2, 8, (0, false), 1), (10, 0, [1, 3]));
    assert_eq!(mixed_lines(2, 8, (1, false), 6), (2, 3, [12, 14]));
    assert_eq!(mixed_lines(2, 8, (1, true), 3), (2, 3, [6, 7]));
    assert_eq!(mixed_lines(2, 8, (1, true), 4), (10, 0, [8, 9]));
}
