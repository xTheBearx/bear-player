//! Flexible macroblock ordering, H.264 section 8.2.2.
use super::Sps;

/// Slice group map description for flexible macroblock ordering.
#[derive(Clone, Debug, PartialEq)]
pub struct Groups {
    pub count: usize,
    pub kind: u32,
    pub runs: Vec<usize>,
    pub boxes: Vec<(usize, usize)>,
    pub reverse: bool,
    pub rate: usize,
    pub ids: Vec<u8>,
}
impl Groups {
    /// Slice group of every macroblock address, section 8.2.2.
    pub fn map(&self, sps: &Sps, field: bool, cycle: usize) -> Vec<u8> {
        let w = sps.cols;
        let h = sps.rows / if sps.frame_only { 1 } else { 2 };
        let size = w * h;
        let first = cycle.saturating_mul(self.rate).min(size);
        let upper = if self.reverse { size - first } else { first };
        let (front, back) = (self.reverse as u8, !self.reverse as u8);
        let mut map = vec![0u8; size];
        match self.kind {
            0 => {
                let mut i = 0;
                for g in (0..self.count).cycle() {
                    if i >= size {
                        break;
                    }
                    let end = i.saturating_add(self.runs[g]).min(size);
                    map[i..end].fill(g as u8);
                    i = end
                }
            }
            1 => {
                for (i, v) in map.iter_mut().enumerate() {
                    *v = ((i % w + i / w * self.count / 2) % self.count) as u8
                }
            }
            2 => {
                map.fill(self.count as u8 - 1);
                for (g, &(a, b)) in self.boxes.iter().enumerate().rev() {
                    for y in a / w..(b / w + 1).min(h) {
                        for x in a % w..b % w + 1 {
                            map[y * w + x] = g as u8
                        }
                    }
                }
            }
            3 => self.box_out(&mut map, (w, h), first),
            4 => {
                map[..upper].fill(front);
                map[upper..].fill(back)
            }
            5 => {
                for k in 0..size {
                    map[k % h * w + k / h] = if k < upper { front } else { back }
                }
            }
            _ => {
                for (v, &g) in map.iter_mut().zip(&self.ids) {
                    *v = g
                }
            }
        }
        if sps.frame_only || field {
            return map;
        }
        (0..size * 2)
            .map(|i| {
                if sps.mbaff {
                    map[i / 2]
                } else {
                    map[i / (2 * w) * w + i % w]
                }
            })
            .collect()
    }

    /// Box-out order expands from the centre, clipping at each boundary.
    fn box_out(&self, map: &mut [u8], (w, h): (usize, usize), first: usize) {
        map.fill(1);
        let (w, h) = (w as i32, h as i32);
        let r = self.reverse as i32;
        let (mut x, mut y) = ((w - r) / 2, (h - r) / 2);
        let (mut left, mut top, mut right, mut bottom) = (x, y, x, y);
        let (mut dx, mut dy) = (r - 1, r);
        let mut k = 0;
        while k < first {
            let v = &mut map[(y * w + x) as usize];
            k += *v as usize;
            *v = 0;
            if dx == -1 && x == left {
                left = (left - 1).max(0);
                x = left;
                (dx, dy) = (0, 2 * r - 1)
            } else if dx == 1 && x == right {
                right = (right + 1).min(w - 1);
                x = right;
                (dx, dy) = (0, 1 - 2 * r)
            } else if dy == -1 && y == top {
                top = (top - 1).max(0);
                y = top;
                (dx, dy) = (1 - 2 * r, 0)
            } else if dy == 1 && y == bottom {
                bottom = (bottom + 1).min(h - 1);
                y = bottom;
                (dx, dy) = (2 * r - 1, 0)
            } else {
                (x, y) = (x + dx, y + dy)
            }
        }
    }
}
