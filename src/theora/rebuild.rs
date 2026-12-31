//! Motion compensation, inverse transform and filtering.
use super::*;

impl Decoder {
    pub(super) fn rebuild(&self, q: &[usize], intra: bool) -> Option<Planes> {
        let s = self.setup.as_ref()?;
        let limit = s.limits[q[0]] as i32;
        let factors = s.chroma.factors()?;

        let plane = |p| self.plane((s, q), p, intra, (limit, factors));
        // Luma has most of the work.
        if s.cols * s.rows > 600 {
            return std::thread::scope(|scope| {
                let one = scope.spawn(|| plane(1));
                let two = scope.spawn(|| plane(2));
                Some([plane(0), one.join().ok()?, two.join().ok()?])
            });
        }
        Some([plane(0), plane(1), plane(2)])
    }

    fn plane(
        &self,
        (s, q): (&Setup, &[usize]),
        p: usize,
        intra: bool,
        (limit, factors): (i32, (usize, usize)),
    ) -> Vec<u8> {
        let (cols, rows, first) = self.map.planes[p];
        let width = cols * 8;
        let mut out = match &self.last {
            Some(last) if !intra => last[p].clone(),
            _ => vec![0; width * rows * 8],
        };
        for y in 0..rows {
            for x in 0..cols {
                let b = first + y * cols + x;
                if !self.coded[b] {
                    continue;
                }
                let place = (x * 8, y * 8);
                let pixels = self.pixels((p, b), width, place, factors);
                let rest = self.residual((p, b), self.modes[b], s, q);
                add(&mut out, width, place, (&pixels, &rest));
            }
        }
        if limit > 0 {
            self.smooth(&mut out, p, limit)
        }
        out
    }
    fn pixels(
        &self,
        (p, b): (usize, usize),
        width: usize,
        place: (usize, usize),
        factors: (usize, usize),
    ) -> Pixels {
        let mode = self.modes[b];
        let mut pixels = [[128u8; 8]; 8];
        let reference = match REFERENCE[mode as usize] {
            0 => None,
            1 => self.last.as_ref(),
            _ => self.golden.as_ref(),
        };
        if let Some(from) = reference {
            let v = self.moves[b];
            // Chroma of half the size has quarters of a sample.
            let shift = |c: usize| {
                let double = p > 0 && [factors.0, factors.1][c] == 2;
                1 + double as i32
            };
            predict(
                (&from[p], width),
                place,
                (v, [shift(0), shift(1)]),
                &mut pixels,
            )
        }
        pixels
    }
    fn residual(&self, (p, b): (usize, usize), mode: u8, s: &Setup, q: &[usize]) -> [[i16; 8]; 8] {
        let set = ((mode != 1) as usize * 3 + p) * 64;
        let values = &self.values[b];
        let dc = values[0] as i32 * s.matrices[set + q[0]][0] as i32;
        let mut rest = [[0i16; 8]; 8];
        if self.counts[b] < 2 {
            let v = ((dc + 15) >> 5) as i16;
            rest = [[v; 8]; 8]
        } else {
            let matrix = &s.matrices[set + q[self.levels[b] as usize]];
            for (i, &v) in values.iter().enumerate().take(self.counts[b] as usize) {
                let c = ZIGZAG[i] as usize;
                rest[c / 8][c % 8] = (v as i32 * matrix[c] as i32) as i16
            }
            rest[0][0] = dc as i16;
            transform(&mut rest)
        }

        rest
    }
    /// Filter the edges of coded blocks.
    fn smooth(&self, out: &mut [u8], p: usize, limit: i32) {
        let (cols, rows, first) = self.map.planes[p];
        let width = cols * 8;

        let mut edge = |at, step, along| filter_edge(out, at, (step, along), limit);
        for y in 0..rows {
            for x in 0..cols {
                let b = first + y * cols + x;
                if !self.coded[b] {
                    continue;
                }
                let at = y * 8 * width + x * 8;
                if x > 0 {
                    edge(at - 2, 1, width)
                }
                if y > 0 {
                    edge(at - 2 * width, width, 1)
                }
                if x + 1 < cols && !self.coded[b + 1] {
                    edge(at + 6, 1, width)
                }
                if y + 1 < rows && !self.coded[b + cols] {
                    edge(at + 6 * width, width, 1)
                }
            }
        }
    }
}

type Pixels = [[u8; 8]; 8];
fn add(
    out: &mut [u8],
    width: usize,
    place: (usize, usize),
    (pixels, rest): (&Pixels, &[[i16; 8]; 8]),
) {
    for (i, (pixels, rest)) in pixels.iter().zip(rest).enumerate() {
        let start = (place.1 + i) * width + place.0;
        for ((o, &p), &r) in out[start..start + 8].iter_mut().zip(pixels).zip(rest) {
            *o = (p as i32 + r as i32).clamp(0, 255) as u8
        }
    }
}
// `at` is the second sample before the edge, `step` leads across it.

fn filter_edge(out: &mut [u8], at: usize, (step, along): (usize, usize), limit: i32) {
    for i in 0..8 {
        let at = at + i * along;
        let [a, b, c, d] = [0, 1, 2, 3].map(|k| out[at + k * step] as i32);
        let v = (a - 3 * b + 3 * c - d + 4) >> 3;
        let size = v.abs();
        let v = (size.min(2 * limit - size)).max(0) * v.signum();
        out[at + step] = (b + v).clamp(0, 255) as u8;
        out[at + 2 * step] = (c - v).clamp(0, 255) as u8
    }
}
fn load(from: &[u8], width: usize, (x, y): (usize, usize), [dx, dy]: [i32; 2]) -> Pixels {
    let height = from.len() / width;
    let (x, y) = (x as i32 + dx, y as i32 + dy);
    let mut b = [[0; 8]; 8];
    if x >= 0 && y >= 0 && x as usize + 8 <= width && y as usize + 8 <= height {
        for (i, row) in b.iter_mut().enumerate() {
            let start = (y as usize + i) * width + x as usize;
            row.copy_from_slice(&from[start..start + 8])
        }
    } else {
        for (i, row) in b.iter_mut().enumerate() {
            let y = (y + i as i32).clamp(0, height as i32 - 1) as usize;
            for (k, v) in row.iter_mut().enumerate() {
                let x = (x + k as i32).clamp(0, width as i32 - 1) as usize;
                *v = from[y * width + x]
            }
        }
    }
    b
}
/// Copy a block, or the mean of two where the motion has a fraction.
fn predict(
    (from, width): (&[u8], usize),
    place: (usize, usize),
    (v, shift): ([i8; 2], [i32; 2]),
    out: &mut Pixels,
) {
    let part = |away: bool| {
        [0, 1].map(|c| {
            let n = v[c] as i32;
            let up = if away { (1 << shift[c]) - 1 } else { 0 };
            ((n.abs() + up) >> shift[c]) * n.signum()
        })
    };
    let (near, far) = (part(false), part(true));

    let sample = |delta| load(from, width, place, delta);
    *out = sample(near);
    if near != far {
        let other = sample(far);
        for (a, b) in out.iter_mut().flatten().zip(other.iter().flatten()) {
            *a = ((*a as u16 + *b as u16) >> 1) as u8
        }
    }
}
// Each lane is one row or column.
type V = [i32; 8];

fn lane(y: V) -> V {
    let c = |k: i32, v: i32| (k * v) >> 16;
    let short = |v: i32| v as i16 as i32;
    const C: [i32; 8] = [0, 64277, 60547, 54491, 46341, 36410, 25080, 12785];
    let t0 = c(C[4], short(y[0] + y[4]));
    let t1 = c(C[4], short(y[0] - y[4]));
    let t2 = c(C[6], y[2]) - c(C[2], y[6]);
    let t3 = c(C[2], y[2]) + c(C[6], y[6]);
    let t4 = c(C[7], y[1]) - c(C[1], y[7]);
    let t5 = c(C[3], y[5]) - c(C[5], y[3]);
    let t6 = c(C[5], y[5]) + c(C[3], y[3]);
    let t7 = c(C[1], y[1]) + c(C[7], y[7]);
    let (t4, t5) = (t4 + t5, c(C[4], short(t4 - t5)));
    let (t7, t6) = (t7 + t6, c(C[4], short(t7 - t6)));
    let (t0, t3) = (t0 + t3, t0 - t3);
    let (t1, t2) = (t1 + t2, t1 - t2);
    let (t6, t5) = (t6 + t5, t6 - t5);
    [
        t0 + t7,
        t1 + t6,
        t2 + t5,
        t3 + t4,
        t3 - t4,
        t2 - t5,
        t1 - t6,
        t0 - t7,
    ]
}
fn step(y: [V; 8]) -> [V; 8] {
    let mut x = [[0i32; 8]; 8];
    for i in 0..8 {
        let y = [0, 1, 2, 3, 4, 5, 6, 7].map(|k: usize| y[k][i]);

        let all = lane(y);
        for (x, v) in x.iter_mut().zip(all) {
            x[i] = v as i16 as i32
        }
    }
    x
}
/// The exact transform of the format, first along rows, then along columns.
fn transform(b: &mut [[i16; 8]; 8]) {
    let columns = std::array::from_fn(|c| std::array::from_fn(|r| b[r][c] as i32));
    let half = step(columns);
    // Now lanes are rows; turn them so that columns are lanes.
    let rows = std::array::from_fn(|r| std::array::from_fn(|c| half[c][r]));
    let done = step(rows);
    for (o, v) in b.iter_mut().zip(&done) {
        for (o, v) in o.iter_mut().zip(v) {
            *o = ((v + 8) >> 4) as i16
        }
    }
}
const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

#[test]
fn fractional_motion_repeats_border_and_rounds_down() {
    let rows = [std::array::from_fn::<_, 8, _>(|i| i as u8 * 3); 8];
    let mut out = [[0; 8]; 8];
    predict(
        (rows.as_flattened(), 8),
        (0, 0),
        ([-1, 0], [1, 1]),
        &mut out,
    );
    assert_eq!(out[0], [0, 1, 4, 7, 10, 13, 16, 19]);
    predict((rows.as_flattened(), 8), (0, 0), ([1, 0], [2, 1]), &mut out);
    assert_eq!(out[7], [1, 4, 7, 10, 13, 16, 19, 21]);
}
