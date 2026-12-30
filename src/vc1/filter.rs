//! Smoothing and deblocking of reconstructed pictures.

use super::*;

impl Work<'_> {
    // Smooth the edges between intra blocks, section 8.5. Samples are only
    // clamped after both directions.
    pub(super) fn smooth(&mut self, starts: &[usize]) {
        let p = self.p;
        if !p.overlap {
            return;
        }
        for plane in 0..3 {
            let mb = if plane == 0 { 2 } else { 1 };
            let (cols, rows) = (mb * self.mw, mb * self.mh);
            let stride = self.frame.strides[plane];
            let line = stride * self.step;
            let base = self.offset * stride;
            let on = |x: usize, y: usize| {
                let bits = self.intra[y / mb * self.mw + x / mb];
                bits & if plane == 0 {
                    32 >> (y % 2 * 2 + x % 2)
                } else {
                    4 >> plane
                } != 0
            };
            let wide = &mut self.wide[plane];
            for vertical in [true, false] {
                // Interlaced frames only smooth sideways.
                if p.interlaced && !vertical {
                    break;
                }
                let (dx, dy, d, step) = if vertical {
                    (1, 0, 1, line)
                } else {
                    (0, 1, line, 1)
                };
                for y in dy..rows {
                    if !vertical && y % mb == 0 && starts.contains(&(y / mb)) {
                        continue;
                    }
                    for x in dx..cols {
                        if !on(x, y) || !on(x - dx, y - dy) {
                            continue;
                        }
                        for i in 0..8 {
                            let at = base + 8 * (y * line + x) + i * step;
                            // Lost macroblocks have nothing to smooth.
                            if wide[at] == i16::MIN || wide[at - d] == i16::MIN {
                                continue;
                            }
                            let outer = wide[at + d] - wide[at - 2 * d];
                            let inner = outer + wide[at] - wide[at - d];
                            let r = 4 - (i % 2) as i16;
                            let a = (outer + r) >> 3;
                            let b = (inner + 7 - r) >> 3;
                            wide[at - 2 * d] += a;
                            wide[at - d] += b;
                            wide[at] -= b;
                            wide[at + d] -= a
                        }
                    }
                }
            }
            for (o, &v) in self.frame.planes[plane].iter_mut().zip(&*wide) {
                if v != i16::MIN {
                    *o = (v as i32 + 128).clamp(0, 255) as u8
                }
            }
        }
    }
    pub(super) fn deblock(&mut self, starts: &[usize]) {
        let p = self.p;
        for plane in 0..3 {
            let mb = if plane == 0 { 2 } else { 1 };
            let cols = mb * self.mw;
            let stride = self.frame.strides[plane];
            let line = stride * self.step;
            let data = &mut self.frame.planes[plane][self.offset * stride..];
            for (i, &start) in starts.iter().enumerate() {
                let end = starts.get(i + 1).copied().unwrap_or(self.mh);
                if p.interlaced {
                    filter_fields(
                        data,
                        stride,
                        p.q,
                        &self.fields,
                        &self.splits,
                        plane,
                        8 * mb * start..8 * mb * end,
                    )
                } else {
                    let edges = match (p.kind, p.field()) {
                        (P, _) | (B, true) => &self.edges[plane][..],
                        _ => &[],
                    };
                    filter_edges(
                        data,
                        line,
                        (cols, mb * start..mb * end),
                        p.q,
                        edges,
                        p.kind == B,
                    )
                }
            }
        }
    }
}
