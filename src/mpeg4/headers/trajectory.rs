//! Sprite displacement syntax and fixed-point motion geometry.
use super::*;

type Steps = [[i64; 2]; 2];

type Corners = [[i64; 2]; 3];
impl Stream {
    /// The motion of the corners of the picture becomes steps per sample.
    pub(super) fn trajectory(&self, b: &mut Bits) -> Option<Warp> {
        let d = self.corner_displacements(b)?;
        let [w, h] = self.size.map(|v| v as i64);
        let s = 2i64 << self.tools.accuracy;
        let r = 16 / s;
        let alpha = (w as u64).next_power_of_two().ilog2().max(1);
        let beta = (h as u64).next_power_of_two().ilog2();
        let (w2, h2) = (1i64 << alpha, 1i64 << beta);

        let [o, right, below] = self.corners(d, s);
        let [v0, v1] = Self::power_corners([w, h], [w2, h2], [o, right, below], r);

        self.trajectory_steps([alpha, beta], [o, v0, v1], s)
    }
    fn trajectory_steps(
        &self,
        [alpha, beta]: [u32; 2],
        [o, v0, v1]: Corners,
        s: i64,
    ) -> Option<Warp> {
        let rho = 3 - self.tools.accuracy;
        let r = 16 / s;
        let (w2, h2) = (1i64 << alpha, 1i64 << beta);
        let half = |v: i64| v >> 1 | v & 1;
        let (offset, delta, shift) = match self.tools.points {
            0 => ([[0; 2]; 2], [[s, 0], [0, s]], [0; 2]),
            1 => ([o, o.map(half)], [[s, 0], [0, s]], [0; 2]),
            2 => {
                let n = alpha + rho;
                let (p, q) = (v0[0] - r * o[0], v0[1] - r * o[1]);
                let delta = [[p, -q], [q, p]];
                (Self::offset(o, delta, (w2, r), n), delta, [n, n + 2])
            }
            _ => {
                let least = alpha.min(beta);
                let (w3, h3) = (w2 >> least, h2 >> least);
                let n = alpha + beta + rho - least;
                let delta = [0, 1].map(|k| [(v0[k] - r * o[k]) * h3, (v1[k] - r * o[k]) * w3]);
                (Self::offset(o, delta, (w2 * h3, r), n), delta, [n, n + 2])
            }
        };
        self.adjust_steps(offset, delta, shift, s)
    }
    fn corners(&self, d: [[i64; 2]; 4], s: i64) -> Corners {
        let [w, h] = self.size.map(|v| v as i64);
        // Corners of the reference in units of the accuracy.
        let corner = |at: i64, d: i64| {
            if self.early_divx() {
                s * at + d
            } else {
                s / 2 * (2 * at + d)
            }
        };
        let o = [0, 1].map(|k| corner(0, d[0][k]));
        let right = [corner(w, d[0][0] + d[1][0]), corner(0, d[0][1] + d[1][1])];
        let below = [corner(0, d[0][0] + d[2][0]), corner(h, d[0][1] + d[2][1])];

        [o, right, below]
    }
    fn power_corners(
        [w, h]: [i64; 2],
        [w2, h2]: [i64; 2],
        [o, right, below]: Corners,
        r: i64,
    ) -> Steps {
        let round = |a: i64, b: i64| (a + a.signum() * (b >> 1)) / b;
        // Corners moved to where the distance is a power of two.
        let far = |side: i64, side2: i64, to: [i64; 2], axis: usize| {
            [0, 1].map(|k| {
                let place = if k == axis { side } else { 0 };
                let v = (side - side2) * (r * o[k]) + side2 * (r * to[k] - 16 * place);
                16 * if k == axis { side2 } else { 0 } + round(v, side)
            })
        };
        let v0 = far(w, w2, right, 0);
        let v1 = far(h, h2, below, 1);

        [v0, v1]
    }
    fn offset(o: [i64; 2], delta: Steps, (w2, r): (i64, i64), n: u32) -> Steps {
        let first = |v: i64| (v << n) + (1 << (n - 1));
        let chroma = |v: i64, d: [i64; 2]| d[0] + d[1] + 2 * w2 * r * v - 16 * w2 + (1 << (n + 1));
        [
            o.map(first),
            [chroma(o[0], delta[0]), chroma(o[1], delta[1])],
        ]
    }
    fn corner_displacements(&self, b: &mut Bits) -> Option<[[i64; 2]; 4]> {
        let mut d = [[0i64; 2]; 4];
        for d in &mut d[..self.tools.points] {
            for (k, v) in d.iter_mut().enumerate() {
                let n = LENGTH.read(b)?;
                if n > 0 {
                    *v = value(b, n)? as i64
                }
                if k == 1 || !self.early_divx() {
                    b.skip(1)?
                }
            }
        }

        Some(d)
    }
    fn adjust_steps(
        &self,
        mut offset: Steps,
        mut delta: Steps,
        shift: [u32; 2],
        s: i64,
    ) -> Option<Warp> {
        let still = s << shift[0];
        let points = if delta == [[still, 0], [0, still]] {
            for (o, n) in offset.iter_mut().zip(shift) {
                *o = o.map(|v| v >> n)
            }
            delta = [[s, 0], [0, s]];
            1
        } else {
            if shift[1] > 16 {
                return None;
            }
            for (o, n) in offset.iter_mut().zip(shift) {
                *o = o.map(|v| v << (16 - n))
            }
            delta = delta.map(|d| d.map(|v| v << (16 - shift[0])));

            self.validate_steps(offset, delta, s)?;
            self.tools.points
        };

        Some(self.warp_parameters(points, offset, delta))
    }
    fn warp_parameters(&self, points: usize, offset: Steps, delta: Steps) -> Warp {
        let small = |v: [[i64; 2]; 2]| v.map(|v| v.map(|v| v as i32));
        Warp {
            points,
            accuracy: self.tools.accuracy,
            offset: small(offset),
            delta: small(delta),
        }
    }

    fn validate_steps(&self, offset: Steps, delta: Steps, s: i64) -> Option<()> {
        let [w, h] = self.size.map(|v| v as i64);
        let large = |v: i64| v.abs() >= i32::MAX as i64;
        for k in 0..2 {
            let far = [w + 16, h + 16];
            let all = |d: [i64; 2]| {
                let v = offset[0][k];
                let [a, b] = [d[0] * far[0], d[1] * far[1]];
                [v + a, v + b, v + a + b, d[0], d[1]].into_iter().any(large)
            };
            let own = delta[k].map(|v| v - (s << 16));
            let [a, b] = [delta[k][0] * far[0], delta[k][1] * far[1]];
            if large(offset[1][k]) || large(a) || large(b) || all(delta[k]) || all(own) {
                return None;
            }
        }

        Some(())
    }
}
