//! Flexible macroblock ordering, H.264 section 8.2.2.
use super::{Reader, Sps};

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
    pub(super) fn parse(r: &mut Reader, count: usize) -> Option<Self> {
        if count > 8 {
            return None;
        }
        let mut g = Self {
            count,
            kind: r.ue(),
            runs: vec![],
            boxes: vec![],
            reverse: false,
            rate: 0,
            ids: vec![],
        };
        g.details(r)?;
        Some(g)
    }
    fn details(&mut self, r: &mut Reader) -> Option<()> {
        let count = self.count;
        match self.kind {
            0 => self.runs = (0..count).map(|_| r.ue() as usize + 1).collect(),
            1 => (),
            2 => {
                self.boxes = (1..count)
                    .map(|_| (r.ue() as usize, r.ue() as usize))
                    .collect()
            }
            3..=5 => {
                self.reverse = r.flag();
                self.rate = r.ue() as usize + 1
            }
            6 => {
                let n = r.ue() as usize + 1;
                if n > 1 << 18 {
                    return None;
                }
                let bits = (count - 1).ilog2() as usize + 1;
                self.ids = (0..n).map(|_| r.get(bits) as u8).collect()
            }
            _ => return None,
        }
        Some(())
    }

    fn interleaved(&self, map: &mut [u8]) {
        let size = map.len();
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
    fn boxes(&self, map: &mut [u8], w: usize, h: usize) {
        map.fill(self.count as u8 - 1);
        for (g, &(a, b)) in self.boxes.iter().enumerate().rev() {
            for y in a / w..(b / w + 1).min(h) {
                for x in a % w..b % w + 1 {
                    map[y * w + x] = g as u8
                }
            }
        }
    }

    fn wipe(&self, map: &mut [u8], (w, h): (usize, usize), upper: usize) {
        let (front, back) = (self.reverse as u8, !self.reverse as u8);
        for k in 0..map.len() {
            map[k % h * w + k / h] = if k < upper { front } else { back }
        }
    }
    fn distribute(&self, map: &mut [u8], (w, h): (usize, usize), cycle: usize) {
        let size = map.len();
        let first = cycle.saturating_mul(self.rate).min(size);
        let upper = if self.reverse { size - first } else { first };
        let (front, back) = (self.reverse as u8, !self.reverse as u8);
        match self.kind {
            0 => self.interleaved(map),
            1 => {
                for (i, v) in map.iter_mut().enumerate() {
                    *v = ((i % w + i / w * self.count / 2) % self.count) as u8
                }
            }
            2 => self.boxes(map, w, h),
            3 => self.box_out(map, (w, h), first),
            4 => {
                map[..upper].fill(front);
                map[upper..].fill(back)
            }
            5 => self.wipe(map, (w, h), upper),
            _ => {
                for (v, &g) in map.iter_mut().zip(&self.ids) {
                    *v = g
                }
            }
        }
    }

    /// Slice group of every macroblock address, section 8.2.2.
    pub fn map(&self, sps: &Sps, field: bool, cycle: usize) -> Vec<u8> {
        let w = sps.cols;
        let h = sps.rows / if sps.frame_only { 1 } else { 2 };
        let size = w * h;
        let mut map = vec![0u8; size];
        self.distribute(&mut map, (w, h), cycle);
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
        let (mut dx, mut dy) = (r - 1, r);

        let mut bounds = [x, y, x, y];
        let mut k = 0;
        while k < first {
            let v = &mut map[(y * w + x) as usize];
            k += *v as usize;
            *v = 0;

            let step = advance((x, y), (dx, dy), &mut bounds, (w, h, r));
            ((x, y), (dx, dy)) = step;
        }
    }
}

fn advance(
    (mut x, mut y): (i32, i32),
    (mut dx, mut dy): (i32, i32),
    bounds: &mut [i32; 4],
    (w, h, r): (i32, i32, i32),
) -> ((i32, i32), (i32, i32)) {
    let [mut left, mut top, mut right, mut bottom] = *bounds;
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

    *bounds = [left, top, right, bottom];
    ((x, y), (dx, dy))
}

#[test]
fn explicit_groups_expand_as_pairs_or_rows_only_for_frames() {
    let mut sps = Sps {
        cols: 3,
        rows: 4,
        frame_only: false,
        ..Sps::default()
    };
    let groups = Groups {
        count: 3,
        kind: 6,
        runs: vec![],
        boxes: vec![],
        reverse: false,
        rate: 0,
        ids: vec![0, 2, 1, 2, 0, 1],
    };
    assert_eq!(groups.map(&sps, true, 0), groups.ids);
    assert_eq!(
        groups.map(&sps, false, 0),
        [0, 2, 1, 0, 2, 1, 2, 0, 1, 2, 0, 1]
    );
    sps.mbaff = true;
    assert_eq!(
        groups.map(&sps, false, 0),
        [0, 0, 2, 2, 1, 1, 2, 2, 0, 0, 1, 1]
    );
    assert_eq!(groups.map(&sps, true, 0), groups.ids);
}

#[test]
fn reverse_box_out_clips_single_columns_and_saturates_large_cycles() {
    let sps = Sps {
        cols: 1,
        rows: 5,
        frame_only: true,
        ..Sps::default()
    };
    let groups = Groups {
        count: 2,
        kind: 3,
        runs: vec![],
        boxes: vec![],
        reverse: true,
        rate: 2,
        ids: vec![],
    };
    assert_eq!(groups.map(&sps, false, 0), [1; 5]);
    assert_eq!(groups.map(&sps, false, 1), [1, 1, 0, 0, 1]);
    assert_eq!(groups.map(&sps, false, usize::MAX), [0; 5]);
}
