//! Overlapping block eligibility and samples for local warping.
use super::*;

impl Tile<'_, '_> {
    pub fn overlappable(&self) -> bool {
        let b = &self.b;
        b.up && (b.col..self.h.mi_cols.min(b.col + b.w4))
            .step_by(2)
            .any(|c| self.at(b.row - 1, c | 1).refs[0] > 0)
            || b.left
                && (b.row..self.h.mi_rows.min(b.row + b.h4))
                    .step_by(2)
                    .any(|r| self.at(r | 1, b.col - 1).refs[0] > 0)
    }
    /// Positions of neighbours before and after motion, for local warping.
    pub fn warp_samples(&self) -> ([[i32; 4]; 8], usize) {
        let b = &self.b;
        let mut list = [[0; 4]; 8];
        let (mut count, mut scanned) = (0, 0);
        let (mut top_left, mut top_right) = (true, true);
        let mut add = |dr: isize, dc: isize| {
            let (row, col) = (b.row as isize + dr, b.col as isize + dc);
            if scanned >= 8 || !self.inside(row, col) {
                return;
            }
            let c = self.at(row as usize, col as usize);
            if !c.written() || c.refs != [b.mi.refs[0], -1] {
                return;
            }
            let (w, h) = (MI_W[c.size as usize] as i32, MI_H[c.size as usize] as i32);
            let y = ((row as i32 & !(h - 1)) * 4 + h * 2 - 1) * 8;
            let x = ((col as i32 & !(w - 1)) * 4 + w * 2 - 1) * 8;
            let (my, mx) = (c.mv[0].y as i32, c.mv[0].x as i32);
            let own = b.mi.mv[0];
            let limit = (b.w4.max(b.h4) as i32 * 4).clamp(16, 112);
            let valid = (my - own.y as i32).abs() + (mx - own.x as i32).abs() <= limit;
            scanned += 1;
            if valid || scanned == 1 {
                list[count] = [y, x, y + my, x + mx];
                count += valid as usize;
            }
        };
        if b.up {
            let n = MI_W[self.at(b.row - 1, b.col).size as usize] as usize;
            if b.w4 <= n {
                let off = b.col & (n - 1);
                top_left &= off == 0;
                top_right &= n - off <= b.w4;
                add(-1, 0);
            } else {
                let mut i = 0;
                while i < b.w4.min(self.h.mi_cols - b.col) {
                    let n = MI_W[self.at(b.row - 1, b.col + i).size as usize] as usize;
                    add(-1, i as isize);
                    i += n.min(b.w4);
                }
            }
        }
        if b.left {
            let n = MI_H[self.at(b.row, b.col - 1).size as usize] as usize;
            if b.h4 <= n {
                top_left &= b.row & (n - 1) == 0;
                add(0, -1);
            } else {
                let mut i = 0;
                while i < b.h4.min(self.h.mi_rows - b.row) {
                    let n = MI_H[self.at(b.row + i, b.col - 1).size as usize] as usize;
                    add(i as isize, -1);
                    i += n.min(b.h4);
                }
            }
        }
        if top_left {
            add(-1, -1);
        }
        if top_right && b.w4.max(b.h4) <= 16 {
            add(-1, b.w4 as isize);
        }
        if count == 0 && scanned > 0 {
            count = 1;
        }
        (list, count)
    }
}
