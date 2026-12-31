//! VC-1 quarter-sample motion interpolation and field-aware edge extension.
use super::*;

const TAPS: [[i32; 4]; 4] = [
    [0; 4], // Unfiltered integer samples
    [-4, 53, 18, -3],
    [-1, 9, 9, -1],
    [-3, 18, 53, -4],
];

type Point = (i32, i32);
type Rows<'a> = [&'a [u8]; 4];

impl View<'_> {
    // Section 8.3.6.5. Keep intermediate values signed and round once per
    // filter pass. The output stride is always one 16-pixel macroblock.
    pub(super) fn fetch(
        &self,
        ((x, y), v): (Point, Vector),
        area: Area,
        (cubic, round): (bool, bool),
        (out, average): (&mut [u8], bool),
    ) {
        let origin = (x + (v[0] >> 2), y + (v[1] >> 2));
        let mut copy = [0; 19 * 19];
        let (data, stride) = self.samples(origin, area, &mut copy);
        let phase = Phase {
            x: (v[0] & 3) as usize,
            y: (v[1] & 3) as usize,
            round: i32::from(round),
        };
        let at = |j: usize| &data[j * stride..][..area.w + 3];
        let line = &mut [0u8; 16][..area.w];
        for j in 0..area.h {
            let rows = [at(j), at(j + 1), at(j + 2), at(j + 3)];
            phase.sample(rows, cubic, line);
            let start = (area.y + j * area.step) * 16 + area.x;
            store(&mut out[start..][..area.w], line, average);
        }
    }

    fn samples<'a>(
        &'a self,
        origin: Point,
        area: Area,
        copy: &'a mut [u8; 19 * 19],
    ) -> (&'a [u8], usize) {
        let (x, y) = origin;
        // The cubic kernel reads one preceding and two following samples.
        let right = x + area.w as i32 + 2;
        let fits = right <= self.w && y + area.h as i32 + 2 <= self.h;
        if x >= 1 && y >= 1 && fits {
            let first = (y - 1) as usize * self.stride + x as usize - 1;
            return (&self.data[first..], self.stride);
        }
        let (rows, _) = copy.as_chunks_mut::<19>();
        for (j, row) in rows.iter_mut().take(area.h + 3).enumerate() {
            let line = self.extended_line(y + j as i32 - 1);
            for (i, v) in row.iter_mut().take(area.w + 3).enumerate() {
                *v = line[(x + i as i32 - 1).clamp(0, self.w - 1) as usize];
            }
        }
        (copy, 19)
    }

    fn extended_line(&self, line: i32) -> &[u8] {
        let line = if self.paired && self.h >= 2 {
            let parity = line & 1;
            line.clamp(parity, self.h - 1 - ((self.h - 1 - parity) & 1))
        } else {
            line.clamp(0, self.h - 1)
        };
        &self.data[line as usize * self.stride..]
    }
}

fn store(out: &mut [u8], line: &[u8], average: bool) {
    if average {
        for (o, &v) in out.iter_mut().zip(line) {
            *o = ((*o as u16 + v as u16 + 1) >> 1) as u8;
        }
    } else {
        out.copy_from_slice(line);
    }
}

struct Phase {
    x: usize,
    y: usize,
    round: i32,
}

fn bits(f: usize) -> i32 {
    if f == 2 { 4 } else { 6 }
}

impl Phase {
    fn sample(&self, rows: Rows, cubic: bool, line: &mut [u8]) {
        if self.x == 0 && self.y == 0 {
            line.copy_from_slice(&rows[1][1..=line.len()]);
        } else if !cubic {
            self.linear(rows, line);
        } else if self.x == 0 {
            let n = bits(self.y);
            for (i, v) in line.iter_mut().enumerate() {
                *v = self.vertical(rows, i + 1, n).clamp(0, 255) as u8;
            }
        } else {
            self.cubic(rows, line);
        }
    }

    fn linear(&self, rows: Rows, line: &mut [u8]) {
        let (fx, fy) = (self.x as i32, self.y as i32);
        for (i, v) in line.iter_mut().enumerate() {
            let left = 4 - fx;
            let f = |p: &[u8]| p[i + 1] as i32 * left + p[i + 2] as i32 * fx;
            let sum = f(rows[1]) * (4 - fy) + f(rows[2]) * fy;
            *v = ((sum + 8 - self.round) >> 4) as u8;
        }
    }

    fn vertical(&self, rows: Rows, i: usize, shift: i32) -> i32 {
        let t = TAPS[self.y];
        let sum = t[0] * rows[0][i] as i32
            + t[1] * rows[1][i] as i32
            + t[2] * rows[2][i] as i32
            + t[3] * rows[3][i] as i32;
        (sum + (1 << (shift - 1)) - 1 + self.round) >> shift
    }

    fn cubic(&self, rows: Rows, line: &mut [u8]) {
        let mut wide = [0i32; 19];
        let mut n = bits(self.x);
        if self.y == 0 {
            for (a, &b) in wide.iter_mut().zip(rows[1]) {
                *a = b as i32;
            }
        } else {
            // A two-dimensional prediction retains seven fractional bits
            // for the horizontal pass.
            let first = n + bits(self.y) - 7;
            n = 7;
            for (i, a) in wide[..line.len() + 3].iter_mut().enumerate() {
                *a = self.vertical(rows, i, first);
            }
        }
        let t = TAPS[self.x];
        for (v, a) in line.iter_mut().zip(wide.windows(4)) {
            let sum = t[0] * a[0] + t[1] * a[1] + t[2] * a[2] + t[3] * a[3];
            *v = ((sum + (1 << (n - 1)) - self.round) >> n).clamp(0, 255) as u8;
        }
    }
}
