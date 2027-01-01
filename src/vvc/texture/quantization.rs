//! Sample addition, inverse quantization and matrix selection.
use super::*;

pub(super) const SCALE: [[i32; 6]; 2] = [[40, 45, 51, 57, 64, 72], [57, 64, 72, 80, 90, 102]];
wide! {
    pub(super) fn add(
        out: &mut [u16], stride: usize, size: (usize, usize), r: &transform::Block, most: i32) {
        let (w, h) = size;
        for (row, r) in out.chunks_mut(stride).zip(r.chunks_exact(w)).take(h) {
            for (d, r) in row[..w].iter_mut().zip(r) {
                *d = (*d as i32 + r).clamp(0, most) as u16
            }
        }
    }
}
wide! {
    /// Multiply levels by one factor. Only `n` columns and rows have any.
    pub(super) fn scale(
        levels: &[i32],
        out: &mut transform::Block,
        stride: usize,
        n: (usize, usize),
        f: i32,
        shift: i32,
    ) {
        let round = 1i32 << (shift - 1);
        for (row, l) in out.chunks_exact_mut(stride).zip(levels.chunks_exact(stride)).take(n.1) {
            for (d, &l) in row[..n.0].iter_mut().zip(l) {
                *d = if f < 1 << 15 {
                    ((l * f + round) >> shift).clamp(-32768, 32767)
                } else {
                    ((l as i64 * f as i64 + round as i64) >> shift).clamp(-32768, 32767) as i32
                }
            }
        }
    }
}
/// Scaling matrix of a block, H.266 table 38.
pub(super) fn matrix_id(intra: bool, c: usize, log: usize) -> usize {
    match (intra, log) {
        (true, 6) if c > 0 => 20 + c,
        (true, _) => 6 * log + c - 10,
        (false, 6) if c == 0 => 27,
        (false, 6) => 23 + c,
        (false, _) if c == 0 => 6 * log - 7,
        (false, _) => 6 * log + c - 7,
    }
}
pub(super) fn matrix_scale(
    (l, id): (&Scaling, usize),
    (levels, out): (&[i32], &mut transform::Block),
    ((lw, lh), n): ((usize, usize), (usize, usize)),
    (f, shift): (i32, i32),
) {
    let log = matrix_log(id);
    let factors = &l.factor[id];
    for y in 0..n.1 {
        let row = ((y << log) >> lh) << log;
        for x in 0..n.0 {
            let v = levels[(y << lw) + x];
            if v == 0 {
                continue;
            }
            let m = if id > 13 && x + y == 0 {
                l.first[id]
            } else {
                factors[row + ((x << log) >> lw)]
            };
            let v = v as i64 * (m as i32 * f) as i64;
            out[(y << lw) + x] = ((v + (1 << (shift - 1))) >> shift).clamp(-32768, 32767) as i32
        }
    }
}
fn matrix_log(id: usize) -> usize {
    match id {
        0..2 => 1,
        2..8 => 2,
        _ => 3,
    }
}
/// Levels that are differences from those on the left or above.
pub(super) fn accumulate(levels: &mut [i32], w: usize, down: bool) {
    if down {
        for i in w..levels.len() {
            levels[i] = (levels[i] + levels[i - w]).clamp(-32768, 32767)
        }
    } else {
        for row in levels.chunks_exact_mut(w) {
            for i in 1..w {
                row[i] = (row[i] + row[i - 1]).clamp(-32768, 32767)
            }
        }
    }
}
#[test]
fn matrix_numbers() {
    assert_eq!(
        [2, 3, 4, 5, 6].map(|l| matrix_id(true, 0, l)),
        [2, 8, 14, 20, 26]
    );
    assert_eq!(
        [2, 3, 4, 5, 6].map(|l| matrix_id(true, 2, l)),
        [4, 10, 16, 22, 22]
    );
    assert_eq!(
        [2, 3, 4, 5, 6].map(|l| matrix_id(false, 0, l)),
        [5, 11, 17, 23, 27]
    );
    assert_eq!(
        [1, 2, 3, 4, 5, 6].map(|l| matrix_id(false, 1, l)),
        [0, 6, 12, 18, 24, 24]
    );
    assert_eq!(
        [1, 2, 3, 4, 5, 6].map(|l| matrix_id(false, 2, l)),
        [1, 7, 13, 19, 25, 25]
    );
}
