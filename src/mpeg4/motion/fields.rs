//! Prediction of luma and chroma for each interlaced field.
use super::*;

impl Motion<'_> {
    /// One vector for the lines of each field.
    pub fn fields(&self, out: &mut Block, mv: [Vector; 2], select: [bool; 2]) {
        for (f, (v, select)) in mv.into_iter().zip(select).enumerate() {
            let (chroma, part) = self.field_luma(out, v, (f, select));
            self.field_chroma(out, (chroma, part), (f, select), v);
        }
    }
    fn field_luma(
        &self,
        out: &mut Block,
        [x, y]: Vector,
        (f, select): (usize, bool),
    ) -> (Vector, [bool; 2]) {
        let low = self.low as u16;
        let field = Some(select as usize);
        let mut b = [0; SIDE * SIDE];
        let bits = 1 + self.quarter as i32;
        let at = [self.at[0] * 16 + (x >> bits), self.at[1] * 8 + (y >> bits)];
        let (src, stride) = self.planes[0].fetch(at, (17, 9), field, &mut b);

        if self.quarter {
            self.field_quarter(out, f, (src, stride), [x, y]);
            let v = [x / 2, y >> 1].map(|v| v >> 1 | v & 1);
            (v.map(|v| v >> 1), v.map(|v| v & 1 != 0))
        } else {
            let t = &mut Target {
                data: &mut out.y[16 * f..],
                stride: 32,
                w: 16,
                h: 8,
            };
            half(t, src, stride, [x & 1 != 0, y & 1 != 0], low);
            self.field_chroma_offset(x, y)
        }
    }
    fn field_chroma_offset(&self, x: i32, y: i32) -> (Vector, [bool; 2]) {
        if self.bugs.half_chroma {
            let v = [x >> 1 | x & 1, y >> 1];
            (v.map(|v| v >> 1), v.map(|v| v & 1 != 0))
        } else {
            ([x >> 2, y >> 2], [x & 3 != 0, y & 3 != 0])
        }
    }
    fn field_quarter(
        &self,
        out: &mut Block,
        f: usize,
        (src, stride): (&[u8], usize),
        [x, y]: Vector,
    ) {
        let low = self.low as u16;
        let part = [x, y].map(|v| (v & 3) as usize);
        for x in [0, 8] {
            let t = &mut Target {
                data: &mut out.y[16 * f + x..],
                stride: 32,
                w: 8,
                h: 8,
            };
            quarter(t, (&src[x..], stride), part, (low, self.bugs.old_quarter));
        }
    }
    fn field_chroma(
        &self,
        out: &mut Block,
        (chroma, part): (Vector, [bool; 2]),
        (f, select): (usize, bool),
        mv: Vector,
    ) {
        let low = self.low as u16;
        let field = Some(select as usize);
        let at = [self.at[0] * 8 + chroma[0], self.at[1] * 4 + chroma[1]];
        for k in 0..2 {
            let plane = &self.planes[k + 1];
            let mut b = [0; SIDE * SIDE];
            let (mut src, mut stride) = plane.fetch(at, (9, 5), field, &mut b);
            let mut joined = [0; SIDE * 5];
            if self.bugs.edge_overlap && k == 0 && select && part[1] && self.outside(mv) {
                self.joined_rows((src, stride), &mut joined, at);
                (src, stride) = (&joined, SIDE);
            }
            let t = &mut Target {
                data: &mut out.c[k][8 * f..],
                stride: 16,
                w: 8,
                h: 4,
            };
            half(t, src, stride, part, low);
        }
    }

    fn joined_rows(&self, (src, stride): (&[u8], usize), joined: &mut [u8; SIDE * 5], at: Vector) {
        for (i, row) in joined
            .as_chunks_mut::<SIDE>()
            .0
            .iter_mut()
            .take(4)
            .enumerate()
        {
            row[..9].copy_from_slice(&src[i * stride..][..9])
        }
        let mut b = [0; SIDE * SIDE];
        let first = [at[0], 2 * at[1]];
        let (row, _) = self.planes[2].fetch(first, (9, 1), None, &mut b);
        joined[4 * SIDE..][..9].copy_from_slice(&row[..9]);
    }
    /// Whether the luma block of a field vector leaves the picture. Some
    /// versions of libavcodec then put the first line of the second chroma
    /// plane over the last one of the first.
    fn outside(&self, [x, y]: Vector) -> bool {
        let [w, h] = self.planes[0].size;
        let bits = 1 + self.quarter as i32;
        let part = (1 << bits) - 1;
        let [px, py] = [self.at[0] * 16 + (x >> bits), self.at[1] * 8 + (y >> bits)];
        px < 0 || py < 0 || px >= w - (x & part) - 15 || py >= h / 2 - (y & part) - 7
    }
}
