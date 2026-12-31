//! Macroblock layout, motion modes and vector reconstruction.
use super::*;

impl Map {
    fn square(&mut self, x: usize, y: usize, fx: usize, fy: usize) {
        let at = |p: usize, x: usize, y: usize| {
            let (w, _, first) = self.planes[p];
            (first + y * w + x) as u32
        };
        let (x, y) = (2 * x, 2 * y);
        let four = [
            at(0, x, y),
            at(0, x + 1, y),
            at(0, x, y + 1),
            at(0, x + 1, y + 1),
        ];
        let mut colour = [0; 8];
        let mut n = 0;
        for p in 1..3 {
            for v in 0..2 / fy {
                for u in 0..2 / fx {
                    colour[n] = at(p, x / fx + u, y / fy + v);
                    n += 1
                }
            }
        }
        self.squares.push((four, colour))
    }
    pub(super) fn new(s: &Setup) -> Self {
        const CURVE: [(usize, usize); 16] = [
            (0, 0),
            (1, 0),
            (1, 1),
            (0, 1),
            (0, 2),
            (0, 3),
            (1, 3),
            (1, 2),
            (2, 2),
            (2, 3),
            (3, 3),
            (3, 2),
            (3, 1),
            (2, 1),
            (2, 0),
            (3, 0),
        ];
        let (fx, fy) = s.chroma.factors().unwrap_or((1, 1));
        let luma = (s.cols * 2, s.rows * 2);
        let small = (luma.0 / fx, luma.1 / fy);
        let mut m = Self::default();
        let mut first = 0;
        for (p, (w, h)) in [luma, small, small].into_iter().enumerate() {
            m.planes[p] = (w, h, first);
            for sy in (0..h).step_by(4) {
                for sx in (0..w).step_by(4) {
                    m.supers.push(m.order.len() as u32);
                    for (x, y) in CURVE.map(|(x, y)| (sx + x, sy + y)) {
                        if x < w && y < h {
                            m.order.push((first + y * w + x) as u32)
                        }
                    }
                }
            }
            first += w * h
        }
        m.supers.push(m.order.len() as u32);
        m.colour = 2 * (2 / fx) * (2 / fy);
        for sy in (0..s.rows).step_by(2) {
            for sx in (0..s.cols).step_by(2) {
                for (x, y) in [(0, 0), (0, 1), (1, 1), (1, 0)].map(|(x, y)| (sx + x, sy + y)) {
                    if x >= s.cols || y >= s.rows {
                        continue;
                    }

                    m.square(x, y, fx, fy);
                }
            }
        }
        m
    }
}
/// One component of a motion vector.
fn component(r: &mut Reader, plain: bool) -> i8 {
    if plain {
        let v = r.get(5) as i8;
        return if r.flag() { -v } else { v };
    }
    let v = match r.get(3) {
        0 => return 0,
        1 => return 1,
        2 => return -1,
        3 => 2,
        4 => 3,
        5 => 4 + r.get(2),
        6 => 8 + r.get(3),
        _ => 16 + r.get(4),
    } as i8;
    if r.flag() { -v } else { v }
}
impl Decoder {
    /// Coding modes and motion of the macroblocks.
    pub(super) fn motion(&mut self, r: &mut Reader) -> Option<()> {
        const MODES: [[u8; 8]; 6] = [
            [3, 4, 2, 0, 1, 5, 6, 7],
            [3, 4, 0, 2, 1, 5, 6, 7],
            [3, 2, 4, 0, 1, 5, 6, 7],
            [3, 2, 0, 4, 1, 5, 6, 7],
            [0, 3, 4, 2, 1, 5, 6, 7],
            [0, 5, 3, 4, 2, 1, 6, 7],
        ];
        let map = &self.map;
        let scheme = r.get(3);
        let mut list = [0; 8];
        match scheme {
            0 => {
                for mode in 0..8 {
                    list[r.get(3)] = mode
                }
            }
            7 => (),
            n => list = MODES[n - 1],
        }
        for (four, colour) in &map.squares {
            let mut mode = 0;
            if four.iter().any(|&b| self.coded[b as usize]) {
                mode = match scheme {
                    7 => r.get(3) as u8,
                    _ => list[r.ones(7)],
                }
            }
            for &b in four.iter().chain(&colour[..map.colour]) {
                self.modes[b as usize] = mode
            }
        }
        let plain = r.flag();
        let mut last = [[0i8; 2]; 2];
        for (four, colour) in &map.squares {
            let mode = self.modes[four[0] as usize];
            let mut read = || [component(r, plain), component(r, plain)];
            if mode == FOUR {
                let mut v = [[0i8; 2]; 4];
                last[1] = last[0];
                for (v, &b) in v.iter_mut().zip(four) {
                    if self.coded[b as usize] {
                        *v = read();
                        last[0] = *v
                    }
                    self.moves[b as usize] = *v
                }
                let half = map.colour / 2;
                for (i, &b) in colour[..map.colour].iter().enumerate() {
                    let mean = |c: usize| {
                        let (sum, n) = match half {
                            1 => (v.iter().map(|v| v[c] as i32).sum::<i32>(), 4),
                            2 => {
                                let row = i % 2 * 2;
                                (v[row][c] as i32 + v[row + 1][c] as i32, 2)
                            }
                            _ => (v[i % 4][c] as i32, 1),
                        };
                        // Halves go away from zero.
                        ((sum.abs() + n / 2) / n * sum.signum()) as i8
                    };
                    self.moves[b as usize] = [mean(0), mean(1)]
                }
                continue;
            }
            let v = match mode {
                2 => {
                    last = [read(), last[0]];
                    last[0]
                }
                3 => last[0],
                4 => {
                    last.swap(0, 1);
                    last[0]
                }
                6 => read(),
                _ => [0; 2],
            };
            for &b in four.iter().chain(&colour[..map.colour]) {
                self.moves[b as usize] = v
            }
        }
        Some(())
    }
}
