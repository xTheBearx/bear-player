//! Coefficient run decoding and DC prediction.
use super::*;

impl Reader<'_> {
    // End-of-block tokens include the current block in the count.
    fn end_run(&mut self, token: i16) -> usize {
        match token {
            0..=2 => token as usize,
            3..=5 => (1 << (token - 1)) - 1 + self.get(token as usize - 1),
            _ => {
                let total = self.get(12);
                if total == 0 {
                    usize::MAX - 1
                } else {
                    total - 1
                }
            }
        }
    }

    fn coefficient(&mut self, token: i16) -> (usize, i16) {
        match token {
            7 | 8 => (self.get(if token == 7 { 3 } else { 6 }) + 1, 0),
            9 => (0, 1),
            10 => (0, -1),
            11 => (0, 2),
            12 => (0, -2),
            13..=16 => (0, self.signed(token - 10)),
            17..=22 => {
                let k = token as usize - 17;
                let minus = self.flag();
                let v = [7, 9, 13, 21, 37, 69][k] + self.get([1, 2, 3, 4, 5, 9][k]) as i16;
                (0, if minus { -v } else { v })
            }
            _ => self.run_value(token),
        }
    }
    fn run_value(&mut self, token: i16) -> (usize, i16) {
        match token {
            23..=27 => (token as usize - 22, self.signed(1)),
            28 | 29 => {
                let v = self.signed(1);
                let few = token == 28;
                (
                    if few {
                        6 + self.get(2)
                    } else {
                        10 + self.get(3)
                    },
                    v,
                )
            }
            _ => {
                let minus = self.flag();
                let v = 2 + self.get(1) as i16;
                let zeros = if token == 30 { 1 } else { 2 + self.get(1) };
                (zeros, if minus { -v } else { v })
            }
        }
    }
}

struct Scan<'a> {
    counts: &'a mut [u8],
    values: &'a mut [[i16; 64]],
    luma: u32,
    left: usize,
}
impl Scan<'_> {
    fn pass(
        &mut self,
        r: &mut Reader,
        open: &mut Vec<(u32, u8)>,
        at: u8,
        pair: [&Tree; 2],
    ) -> Option<()> {
        let total = open.len();
        let mut kept = 0;
        for i in 0..total {
            let (b, next) = open[i];
            if next > at {
                open[kept] = (b, next);
                kept += 1;
                continue;
            }
            let next = self.token(r, pair, b, at)?;
            if next < 64 {
                open[kept] = (b, next as u8);
                kept += 1
            }
        }
        open.truncate(kept);
        Some(())
    }

    fn token(&mut self, r: &mut Reader, pair: [&Tree; 2], b: u32, at: u8) -> Option<usize> {
        let place = b as usize;
        self.counts[place] = at;
        if self.left > 0 {
            self.left -= 1;
            return Some(64);
        }
        let token = pair[(b >= self.luma) as usize].next(r);

        if token <= 6 {
            self.left = r.end_run(token);
            return Some(64);
        }

        self.put(at, place, r.coefficient(token))
    }
    fn put(&mut self, at: u8, place: usize, (zeros, value): (usize, i16)) -> Option<usize> {
        let mut next = at as usize + zeros;
        if value != 0 {
            *self.values[place].get_mut(next)? = value;
            next += 1;
            self.counts[place] = next as u8
        } else if next > 64 {
            return None;
        }
        Some(next)
    }
}
fn combine(l: i32, dl: i32, d: i32) -> i32 {
    let v = (29 * (l + d) - 26 * dl) / 32;
    if (v - d).abs() > 128 {
        d
    } else if (v - l).abs() > 128 {
        l
    } else if (v - dl).abs() > 128 {
        dl
    } else {
        v
    }
}

fn estimate([l, dl, d, dr]: [Option<i32>; 4], previous: i32) -> i32 {
    match (l, dl, d, dr) {
        (Some(l), Some(dl), Some(d), _) => combine(l, dl, d),
        (Some(l), _, _, Some(dr)) => (75 * l + 53 * dr) / 128,
        (Some(l), _, Some(d), None) => (l + d) / 2,
        (Some(l), ..) => l,
        (None, Some(dl), Some(d), Some(dr)) => (3 * (dl + dr) + 10 * d) / 16,
        (None, Some(dl), None, Some(dr)) => (dl + dr) / 2,
        (None, _, Some(d), _) => d,

        (None, dl, None, dr) => dl.or(dr).unwrap_or(previous),
    }
}
impl Decoder {
    /// Coefficients of all blocks, one position after the other.
    pub(super) fn tokens(&mut self, r: &mut Reader, list: &[u32]) -> Option<()> {
        let trees = &self.setup.as_ref()?.trees;
        let luma = self.map.planes[1].2 as u32;
        for &b in list {
            self.values[b as usize] = [0; 64];
            self.counts[b as usize] = 0
        }
        // Blocks that go on, and their next positions.
        let mut open: Vec<(u32, u8)> = list.iter().map(|&b| (b, 0)).collect();

        let mut scan = Scan {
            counts: &mut self.counts,
            values: &mut self.values,
            luma,
            left: 0,
        };
        let mut tables = [0; 2];
        for at in 0..64u8 {
            if at < 2 {
                tables = [r.get(4), r.get(4)]
            }
            let group = 16 * [1, 6, 15, 28].iter().filter(|&&n| at >= n).count();
            let pair = tables.map(|t| &trees[group + t]);
            scan.pass(r, &mut open, at, pair)?;
        }
        Some(())
    }
    /// Add the predictions of the first coefficients.
    pub(super) fn direct(&mut self) {
        for (w, h, first) in self.map.planes {
            let mut last = [0i32; 3];
            for y in 0..h {
                for x in 0..w {
                    let b = first + y * w + x;
                    self.predict_dc(b, (x, y), w, &mut last)
                }
            }
        }
    }

    fn predict_dc(&mut self, b: usize, (x, y): (usize, usize), w: usize, last: &mut [i32; 3]) {
        if !self.coded[b] {
            return;
        }
        let kind = REFERENCE[self.modes[b] as usize];
        let near = |usable: bool, at: usize| {
            let good = usable && self.coded[at] && REFERENCE[self.modes[at] as usize] == kind;
            good.then(|| self.values[at][0] as i32)
        };
        let l = near(x > 0, b.wrapping_sub(1));
        let dl = near(x > 0 && y > 0, b.wrapping_sub(w + 1));
        let d = near(y > 0, b.wrapping_sub(w));
        let dr = near(y > 0 && x + 1 < w, b.wrapping_sub(w).wrapping_add(1));

        let guess = estimate([l, dl, d, dr], last[kind as usize]);
        let v = (self.values[b][0] as i32 + guess) as i16;
        self.values[b][0] = v;
        last[kind as usize] = v as i32
    }
}

#[test]
fn predictor_prefers_nearest_matching_reference() {
    assert_eq!(estimate([None; 4], -17), -17);
    assert_eq!(estimate([Some(32), Some(-500), Some(40), None], 0), 40);
    assert_eq!(estimate([None, Some(-4), None, Some(1)], 0), -1);
    assert_eq!(estimate([Some(128), None, None, Some(0)], 0), 75);
}
