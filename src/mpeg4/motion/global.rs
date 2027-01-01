//! Affine sprite motion and global translation.
use super::*;

impl Motion<'_> {
    /// The motion of the background.
    pub fn global(&self, out: &mut Block, w: &Warp) {
        let Self { at: [x, y], .. } = *self;
        if w.points == 1 {
            return self.shifted(out, w);
        }
        let round = (1 << (2 * w.accuracy + 1)) - self.low as i32;
        let start = |plane: usize, side: i32| {
            [0, 1].map(|i| {
                w.offset[plane][i]
                    .wrapping_add(w.delta[i][0].wrapping_mul(side).wrapping_mul(x))
                    .wrapping_add(w.delta[i][1].wrapping_mul(side).wrapping_mul(y))
            })
        };
        let luma = start(0, 16);
        warp((&mut out.y, 16), &self.planes[0], luma, (w, round));
        let chroma = start(1, 8);
        for (c, p) in out.c.iter_mut().zip(&self.planes[1..]) {
            let size = [0, 1].map(|i| (self.planes[0].size[i] + 1) >> 1);
            warp((c, 8), &Plane { size, ..*p }, chroma, (w, round))
        }
    }
    // One point only shifts the picture, in up to sixteenths of a sample.
    fn shifted(&self, out: &mut Block, w: &Warp) {
        let low = self.low as u16;
        for k in 0..3 {
            let side = if k == 0 { 16 } else { 8 };

            let (at, part) = self.shift_position(w, k, side);
            let n = side as usize;
            let mut b = [0; SIDE * SIDE];
            let (src, stride) = self.planes[k].fetch(at, (n + 1, n + 1), None, &mut b);
            let data = if k == 0 {
                &mut out.y[..]
            } else {
                &mut out.c[k - 1][..]
            };
            if k == 0 && (part[0] | part[1]) & 7 == 0 {
                let t = &mut Target {
                    data,
                    stride: n,
                    w: n,
                    h: n,
                };
                half(t, src, stride, part.map(|v| v != 0), low);
            } else {
                sixteenth(data, n, src, stride, part.map(|v| v as u16), 128 - low)
            }
        }
    }

    fn shift_position(&self, w: &Warp, k: usize, side: i32) -> (Vector, Vector) {
        let bits = w.accuracy + 1;
        let v = w.offset[usize::from(k > 0)];
        let mut at = [0, 1].map(|i| self.at[i] * side + (v[i] >> bits));
        let mut part = v.map(|v| (v << (4 - bits)) & 15);
        for i in 0..2 {
            let end = self.size[i] >> u32::from(k > 0);
            at[i] = at[i].clamp(-side, end);
            if at[i] == end {
                part[i] = 0
            }
        }

        (at, part)
    }
}
