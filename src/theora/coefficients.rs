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
        let mut left = 0usize;
        let mut tables = [0; 2];
        for at in 0..64u8 {
            if at < 2 {
                tables = [r.get(4), r.get(4)]
            }
            let group = 16 * [1, 6, 15, 28].iter().filter(|&&n| at >= n).count();
            let pair = tables.map(|t| &trees[group + t]);
            let total = open.len();
            let mut kept = 0;
            for i in 0..total {
                let (b, next) = open[i];
                if next > at {
                    open[kept] = (b, next);
                    kept += 1;
                    continue;
                }
                let place = b as usize;
                self.counts[place] = at;
                if left > 0 {
                    left -= 1;
                    continue;
                }
                let token = pair[(b >= luma) as usize].next(r);

                if token <= 6 {
                    left = r.end_run(token);
                    continue;
                }
                let (zeros, value) = r.coefficient(token);
                let mut next = at as usize + zeros;
                if value != 0 {
                    *self.values[place].get_mut(next)? = value;
                    next += 1;
                    self.counts[place] = next as u8
                } else if next > 64 {
                    return None;
                }
                if next < 64 {
                    open[kept] = (b, next as u8);
                    kept += 1
                }
            }
            open.truncate(kept)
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
                    if !self.coded[b] {
                        continue;
                    }
                    let kind = REFERENCE[self.modes[b] as usize];
                    let near = |usable: bool, at: usize| {
                        let good =
                            usable && self.coded[at] && REFERENCE[self.modes[at] as usize] == kind;
                        good.then(|| self.values[at][0] as i32)
                    };
                    let l = near(x > 0, b.wrapping_sub(1));
                    let dl = near(x > 0 && y > 0, b.wrapping_sub(w + 1));
                    let d = near(y > 0, b.wrapping_sub(w));
                    let dr = near(y > 0 && x + 1 < w, b.wrapping_sub(w).wrapping_add(1));
                    let guess = match (l, dl, d, dr) {
                        (None, None, None, None) => last[kind as usize],
                        (Some(l), Some(dl), Some(d), _) => {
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
                        (Some(l), _, _, Some(dr)) => (75 * l + 53 * dr) / 128,
                        (Some(l), _, Some(d), None) => (l + d) / 2,
                        (Some(l), ..) => l,
                        (None, Some(dl), Some(d), Some(dr)) => (3 * (dl + dr) + 10 * d) / 16,
                        (None, Some(dl), None, Some(dr)) => (dl + dr) / 2,
                        (None, _, Some(d), _) => d,
                        (None, Some(dl), None, None) => dl,
                        (None, None, None, Some(dr)) => dr,
                    };
                    let v = (self.values[b][0] as i32 + guess) as i16;
                    self.values[b][0] = v;
                    last[kind as usize] = v as i32
                }
            }
        }
    }
}
