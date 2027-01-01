//! VC-1 vector deltas, field scaling and neighbour selection.
use super::*;

// Tables 113 to 115, indexed by the distance between reference fields.
const FIRST: [[i32; 7]; 4] = [
    [128, 512, 219, 32, 8, 37, 10],
    [192, 341, 236, 48, 12, 20, 5],
    [213, 307, 242, 53, 13, 14, 4],
    [224, 293, 245, 56, 14, 11, 3],
];
const SECOND: [[i32; 7]; 4] = [
    [128, 512, 219, 32, 8, 37, 10],
    [64, 1024, 204, 16, 4, 52, 13],
    [43, 1536, 200, 11, 3, 56, 14],
    [32, 2048, 198, 8, 2, 58, 15],
];
const BACKWARD: [[i32; 7]; 4] = [
    [171, 384, 230, 43, 11, 26, 7],
    [205, 320, 239, 51, 13, 17, 4],
    [219, 299, 244, 55, 14, 12, 3],
    [228, 288, 246, 57, 14, 10, 3],
];

impl Work<'_> {
    pub(super) fn difference(&self, b: &mut Bits, code: usize) -> Option<Vector> {
        const BITS: [usize; 6] = [0, 2, 3, 4, 5, 8];
        const BASE: [i32; 6] = [0, 1, 3, 7, 15, 31];
        let half = usize::from(self.p.halfpel);
        let mut d = [0; 2];
        // The last code says that a block has no vector.
        if code > 35 {
            return None;
        }
        for (i, d) in d.iter_mut().enumerate() {
            let part = if i == 0 { code % 6 } else { code / 6 };
            let value = if code == 35 {
                b.get(WIDTHS[self.p.range][i] - half)? as i32
            } else if part == 0 {
                0
            } else {
                let extra = b.get(BITS[part] - if part == 5 { half } else { 0 })? as i32;
                let v = BASE[part] + (extra >> 1);
                if extra & 1 == 0 { v } else { -v }
            };
            *d = value << half;
        }
        Some(d)
    }

    fn delta_components(&self, b: &mut Bits, code: usize, row: usize) -> Option<Vector> {
        let p = self.p;
        let mut d = [0; 2];
        for (axis, n) in [(0, (code + 1) % 9), (1, row)] {
            if n > 0 {
                let extra = p.extend >> axis & 1;
                let bits = b.get(n + extra)? as i32;
                let v = (1 << (n - 1 + extra)) - extra as i32 + (bits >> 1);
                d[axis] = if bits & 1 == 0 { v } else { -v }
            }
        }

        Some(d)
    }

    // One of interlaced pictures, sections 10.3.5.4.2 and 10.5.4.3. The
    // second result asks for the less likely reference field.
    pub(super) fn delta(&self, b: &mut Bits) -> Option<(Vector, bool)> {
        let p = self.p;
        let widths = WIDTHS[p.range];
        let (code, last) = if p.two {
            (CODES.double[p.vectors].read(b)?, 125)
        } else {
            (CODES.single[p.vectors].read(b)?, 71)
        };
        let mut flip = false;
        let mut d = if code == last {
            let mut d = [b.get(widths[0])? as i32, b.get(widths[1])? as i32];
            if p.two {
                flip = d[1] & 1 != 0;
                d[1] = (d[1] + 1) >> 1
            }
            d
        } else {
            let mut row = (code + 1) / 9;
            if p.two {
                flip = row & 1 != 0;
                row >>= 1
            }
            self.delta_components(b, code, row)?
        };
        if p.halfpel {
            d = d.map(|v| 2 * v)
        }
        Some((d, flip))
    }

    fn side(&self, u: usize, right: bool) -> usize {
        if !right {
            u + 6
        } else if self.p.field() {
            u - 2
        } else {
            u - 1
        }
    }
    // Entries of the neighbours above, to the left and above to the side,
    // figures 115 and 116.
    pub(super) fn neighbours(&self, k: usize, j: usize, split: bool) -> [Option<usize>; 3] {
        let w = self.mw;
        let i = 4 * k;
        let (x, y) = (k % w, k / w);
        let up = (y > self.top).then(|| i.wrapping_sub(4 * w));
        let left = (x > 0).then(|| i - 4);
        let right = x + 1 == w;
        match (j, split) {
            (0, false) => {
                let side = up.filter(|_| w > 1).map(|u| self.side(u, right));
                [up.map(|u| u + 2), left.map(|l| l + 1), side]
            }
            (0, true) => [
                up.map(|u| u + 2),
                left.map(|l| l + 1),
                up.map(|u| if x == 0 { u + 3 } else { u - 1 }),
            ],
            (1, _) => [
                up.map(|u| u + 3),
                Some(i),
                up.map(|u| if right { u + 2 } else { u + 6 }),
            ],
            (2, _) => [Some(i), left.map(|l| l + 3), Some(i + 1)],
            _ => [Some(i + 1), Some(i + 2), Some(i)],
        }
    }

    fn scale_table(&self, dir: usize) -> ([i32; 7], bool) {
        let p = self.p;
        let distance = p.distances[dir].min(3);
        // The first field of a B picture reverses both roles for the future.
        let backward = p.kind == B && !p.second && dir == 1;
        let t = if backward {
            BACKWARD
        } else if (dir == 1) != p.second {
            SECOND
        } else {
            FIRST
        }[distance];

        (t, backward)
    }
    // Scale a vector which refers to the other field, tables 113 to 115.
    pub(super) fn scale(&self, v: i32, axis: usize, same: bool, dir: usize) -> i32 {
        let p = self.p;
        let half = u32::from(p.halfpel);
        let v = v >> half;
        let (t, backward) = self.scale_table(dir);
        if same == backward {
            return ((v * t[0]) >> 8) << half;
        }
        let scaled = if v.abs() > [255, 63][axis] {
            v
        } else if v.abs() < t[3 + axis] {
            (v * t[1]) >> 8
        } else {
            ((v * t[2]) >> 8) + if v < 0 { -t[5 + axis] } else { t[5 + axis] }
        };
        let limit = 1 << (WIDTHS[p.range][axis] - 1 - axis);
        let bias = i32::from(axis == 1 && p.bottom && !same);
        scaled.clamp(bias - limit, limit - 1 + bias) << half
    }

    fn field_neighbours(
        &self,
        (k, j, split): (usize, usize, bool),
        dir: usize,
        flip: bool,
    ) -> ([Option<Vector>; 3], bool) {
        let p = self.p;
        let [a, c, d] = self
            .neighbours(k, j, split)
            .map(|i| i.and_then(|i| Some((self.mv[dir][i], self.same[dir][i]?))));
        let same = if p.two {
            let near = [a, c, d].iter().flatten().filter(|v| v.1).count();
            let far = [a, c, d].iter().flatten().count() - near;
            (near > far) != flip
        } else {
            p.same
        };

        let scaled = [a, c, d].map(|n| {
            n.map(|(v, s)| {
                if s == same {
                    v
                } else {
                    [0, 1].map(|axis| self.scale(v[axis], axis, same, dir))
                }
            })
        });
        (scaled, same)
    }

    /// Distant neighbours use one extra bit to select a predictor.
    pub(super) fn hybrid(
        b: &mut Bits,
        v: Vector,
        a: Option<Vector>,
        c: Option<Vector>,
    ) -> Option<Vector> {
        if let (Some(a), Some(c)) = (a, c)
            && [a, c]
                .iter()
                .any(|n| (v[0] - n[0]).abs() + (v[1] - n[1]).abs() > 32)
        {
            return Some(if b.flag()? { a } else { c });
        }
        Some(v)
    }

    fn field_median([a, c, d]: [Option<Vector>; 3]) -> Vector {
        match (a, c, d) {
            (None, None, None) => [0; 2],
            (Some(v), None, None) | (None, Some(v), None) | (None, None, Some(v)) => v,
            _ => {
                let [a, c, d] = [a, c, d].map(Option::unwrap_or_default);
                [median(a[0], c[0], d[0]), median(a[1], c[1], d[1])]
            }
        }
    }

    // Predict and store a vector of a field, section 10.3.5.4.3, for one
    // block or for all four.
    pub(super) fn field_vector(
        &mut self,
        b: &mut Bits,
        (k, j, split): (usize, usize, bool),
        dir: usize,
        (delta, flip): (Vector, bool),
    ) -> Option<()> {
        let p = self.p;
        let (near, same) = self.field_neighbours((k, j, split), dir, flip);
        let mut v = Self::field_median(near);
        if p.kind == P {
            v = Self::hybrid(b, v, near[0], near[1])?;
        }
        let widths = WIDTHS[p.range];
        // Half sample vectors have the same range in their own unit.
        let half = usize::from(p.halfpel);
        let bias = i32::from(!same && p.bottom) << half;
        let i = 4 * k + j;
        let end = if split { i + 1 } else { i + 4 };
        let v = [
            wrap(v[0] + delta[0], 1 << (widths[0] - 1) << half),
            wrap(
                v[1] + delta[1] - bias,
                1 << (widths[1] - 1 - usize::from(p.two)) << half,
            ) + bias,
        ];
        self.mv[dir][i..end].fill(v);
        self.same[dir][i..end].fill(Some(same));
        Some(())
    }
}

#[test]
fn hybrid_only_reads_a_selector_beyond_the_distance_limit() {
    let mut b = Bits::new(&[0x80]);
    let v = [0, 0];
    let a = Some([-22, 10]);
    let c = Some([12, -21]);
    assert_eq!(Work::hybrid(&mut b, v, a, Some(v)), Some(v));
    assert_eq!(Work::hybrid(&mut b, v, None, c), Some(v));
    assert_eq!(b.pos, 0);
    assert_eq!(Work::hybrid(&mut b, v, a, c), a);
    assert_eq!(Work::hybrid(&mut b, v, a, c), c);
    assert_eq!(b.pos, 2);
    assert_eq!(Work::hybrid(&mut Bits::new(&[]), v, a, c), None);
}
