//! Coefficients and reconstruction (sections 6.4.21 to 6.4.26 and 8.6).
use super::block::{Mi, Tile};
use super::probs::bit;
use super::tables::*;
use super::{intra, transform};
use std::sync::LazyLock;

/// Positions in coding order, each with the two neighbours giving its context.
type Scan = Vec<[u16; 3]>;
static SCANS: LazyLock<[[Scan; 3]; 4]> = LazyLock::new(|| {
    let scans: [[&[u16]; 3]; 4] = [
        [&S4, &R4, &C4],
        [&S8, &R8, &C8],
        [&S16, &R16, &C16],
        [&S32, &S32, &S32],
    ];
    std::array::from_fn(|size| {
        let n = 4 << size as u16;
        std::array::from_fn(|kind| {
            let near = |&p: &u16| {
                let (y, x) = (p / n, p % n);
                let (up, left) = (p.wrapping_sub(n), p.wrapping_sub(1));
                match (y, x) {
                    (0, 0) => [0, 0, 0],
                    (0, _) => [p, left, left],
                    (_, 0) => [p, up, up],
                    _ if kind == 1 => [p, left, left],
                    _ if kind == 2 => [p, up, up],
                    _ => [p, up, left],
                }
            };
            scans[size][kind].iter().map(near).collect()
        })
    })
});
/// Probabilities of larger values for each model probability.
static TAILS: LazyLock<Vec<[u8; 8]>> = LazyLock::new(|| {
    (0..256usize)
        .map(|p| {
            let k = p.saturating_sub(1) / 2 * 8;
            std::array::from_fn(|i| match p % 2 {
                1 => PARETO[k + i],
                _ => ((PARETO[k + i] as u16 + PARETO[k + 8 + i] as u16) >> 1) as u8,
            })
        })
        .collect()
});
/// Bands of the first coefficients. Later ones are in the last band.
const BANDS: [[u8; 22]; 2] = [
    [
        0, 1, 1, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 5, 5, 5, 5, 5, 5, 5, 5, 5,
    ],
    [
        0, 1, 1, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 5,
    ],
];
const EXTRA: [&[u8]; 6] = [
    &[159],
    &[165, 145],
    &[173, 148, 140],
    &[176, 155, 140, 135],
    &[180, 157, 141, 134, 130],
    &[
        254, 254, 254, 252, 249, 243, 230, 196, 177, 153, 140, 133, 130, 129,
    ],
];
/// Transform by intra mode: bit 0 for sine columns, bit 1 for sine rows.
const KINDS: [u8; 10] = [0, 1, 2, 0, 3, 1, 2, 2, 1, 3];

/// Coefficients of a transform block, all zero between blocks.
pub struct Coeffs {
    pub values: [i32; 1024],
    energy: [u8; 1024],
}
impl Default for Coeffs {
    fn default() -> Self {
        Self {
            values: [0; 1024],
            energy: [0; 1024],
        }
    }
}
/// Decode the residual of a block, after predicting it when intra coded.
/// Returns whether it has any.
pub fn block(t: &mut Tile, m: &Mi, row: usize, col: usize) -> bool {
    let h = t.h;
    let inter = m.inter();
    let mut any = false;
    if inter && m.skip {
        for p in 0..3 {
            clear(t, m, p, row, col);
        }
        return false;
    }
    for plane in 0..3 {
        let (sx, sy) = h.format.sub(plane);
        let (bw, bh) = (
            (WIDE[m.size as usize] as usize * 2) >> sx,
            (HIGH[m.size as usize] as usize * 2) >> sy,
        );
        let mut tx = m.tx as usize;
        if plane > 0 {
            tx = if m.size < BLOCK_8X8 {
                0
            } else {
                tx.min(bw.min(bh).max(1).ilog2() as usize)
            };
        }
        if m.skip {
            clear(t, m, plane, row, col);
        }
        let n = 1 << tx;
        // In units of 4 samples.
        let (x0, y0) = ((col * 2) >> sx, (row * 2) >> sy);
        let (cols, rows) = ((h.cols * 2) >> sx, (h.rows * 2) >> sy);
        for y in (0..bh).step_by(n) {
            for x in (0..bw).step_by(n) {
                let (px, py) = (x0 + x, y0 + y);
                let inside = px < cols && py < rows;
                let mut eob = 0;
                if inside {
                    let mut kind = 0;
                    if !inter {
                        let mode = if plane > 0 {
                            m.uv_mode
                        } else if m.size < BLOCK_8X8 {
                            m.modes[2 * y + x]
                        } else {
                            m.mode
                        };
                        let place = intra::Place {
                            x: px * 4,
                            y: py * 4,
                            n: 4 * n,
                            left: x > 0 || col > t.start,
                            right: x + n < bw,
                            limits: [cols * 4, rows * 4],
                        };
                        intra::predict(&mut t.w.planes[plane], place, mode, h.format.depth);
                        if plane == 0 && tx < 3 && !h.modes.lossless {
                            kind = KINDS[mode as usize] as usize;
                        }
                    }
                    if !m.skip {
                        eob = tokens(t, m, plane, tx, kind, px, py & (15 >> sy), n);
                        if eob > 0 {
                            any = true;
                            let p = &mut t.w.planes[plane];
                            let stride = p.stride;
                            let out = p.from(px * 4, py * 4);
                            let values = &mut t.w.coeffs.values;
                            if h.modes.lossless {
                                transform::walsh(values, out, stride, h.format.depth);
                            } else {
                                transform::inverse(
                                    values,
                                    tx,
                                    kind,
                                    eob,
                                    out,
                                    stride,
                                    h.format.depth,
                                );
                            }
                        }
                    }
                }
                if !m.skip {
                    // Blocks outside the picture count as empty.
                    let v = (eob > 0) as u8;
                    let above = &mut t.w.above.nonzero[plane][px..];
                    let n = n.min(above.len());
                    for (i, a) in above[..n].iter_mut().enumerate() {
                        *a = v & (px + i < cols) as u8;
                    }
                    let from = py & (15 >> sy);
                    for i in 0..n {
                        t.left.nonzero[plane][from + i] = v & (py + i < rows) as u8;
                    }
                }
            }
        }
    }
    any
}
fn clear(t: &mut Tile, m: &Mi, plane: usize, row: usize, col: usize) {
    let (sx, sy) = t.h.format.sub(plane);
    let w = (WIDE[m.size as usize] as usize * 2) >> sx;
    let h = (HIGH[m.size as usize] as usize * 2) >> sy;
    t.w.above.nonzero[plane][(col * 2) >> sx..][..w].fill(0);
    t.left.nonzero[plane][((row * 2) >> sy) & (15 >> sy)..][..h].fill(0);
}
/// Read and scale the coefficients of a transform block. Returns the position
/// after the last one.
#[allow(clippy::too_many_arguments)]
fn tokens(
    t: &mut Tile,
    m: &Mi,
    plane: usize,
    tx: usize,
    kind: usize,
    x: usize,
    y: usize,
    n: usize,
) -> usize {
    let above = t.w.above.nonzero[plane][x..].iter().take(n);
    let above = above.fold(0, |a, b| a | b);
    let left = t.left.nonzero[plane][y..][..n].iter().fold(0, |a, b| a | b);
    let mut ctx = (above + left) as usize;
    let steps = t.h.steps[m.segment as usize & 7][(plane > 0) as usize];
    let base = ((tx * 2 + (plane > 0) as usize) * 2 + m.inter() as usize) * 108;
    let probs: &[u8; 108] = t.probs.coeff[base..][..108].try_into().unwrap();
    let counts: &mut [[u32; 2]; 108] = (&mut t.counts.coeff[base..][..108]).try_into().unwrap();
    let scan = &SCANS[tx][if kind == 3 { 0 } else { kind }][..];
    let bands = &BANDS[(tx > 0) as usize];
    let depth = t.h.format.depth;
    let Coeffs { values, energy } = &mut t.w.coeffs;
    // A copy can stay in registers.
    let mut reader = t.r.clone();
    let r = &mut reader;
    let mut end = scan.len();
    let mut check = true;
    let mut step = steps[0];
    for (i, &[pos, a, b]) in scan.iter().enumerate() {
        let pos = pos as usize & 1023;
        if i > 0 {
            ctx =
                (1 + energy[a as usize & 1023] as usize + energy[b as usize & 1023] as usize) >> 1;
        }
        let at = ((bands[i.min(21)] as usize * 6 + ctx) * 3).min(105);
        if check && !bit(r, probs[at], &mut counts[at]) {
            end = i;
            break;
        }
        check = bit(r, probs[at + 1], &mut counts[at + 1]);
        if !check {
            energy[pos] = 0;
            step = steps[1];
            continue;
        }
        let mut v = 1;
        energy[pos] = 1;
        if bit(r, probs[at + 2], &mut counts[at + 2]) {
            let p = &TAILS[probs[at + 2] as usize];
            (v, energy[pos]) = large(r, p, depth);
        }
        let v = (v as i64 * step as i64 >> (tx == 3) as u32) as i32;
        values[pos] = if r.flag() { v.wrapping_neg() } else { v };
        step = steps[1];
    }
    t.r = reader;
    end
}
/// Read a value above one, returning it and its class.
fn large(r: &mut crate::range::Reader, p: &[u8; 8], depth: usize) -> (i32, u8) {
    if !r.bit(p[0]) {
        if !r.bit(p[1]) {
            return (2, 2);
        }
        return (3 + r.bit(p[2]) as i32, 3);
    }
    let (class, first) = if !r.bit(p[3]) {
        r.bit(p[4]).then_some((1, 7)).unwrap_or((0, 5))
    } else if !r.bit(p[5]) {
        r.bit(p[6]).then_some((3, 19)).unwrap_or((2, 11))
    } else {
        r.bit(p[7]).then_some((5, 67)).unwrap_or((4, 35))
    };
    let mut v = 0;
    if class == 5 {
        for _ in 8..depth {
            v = v * 2 + r.bit(255) as i32;
        }
    }
    for &p in EXTRA[class] {
        v = v * 2 + r.bit(p) as i32;
    }
    (first + v, if class < 2 { 4 } else { 5 })
}
