//! Coefficients and reconstruction (sections 6.4.21 to 6.4.26 and 8.6).
use super::block::{Mi, Tile};
use super::header::Header;
use super::probs::bit;
use super::tables::*;
use super::{intra, transform};
use crate::planar::Plane;
use crate::pool::Writer;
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

/// Results of parsing that reconstruction needs besides the modes. They
/// cover a superblock, or a whole frame when that is parsed first.
#[derive(Default)]
pub struct Log {
    /// Row and column of each block.
    pub blocks: Vec<[u16; 2]>,
    /// Number of coded coefficients of each transform block inside the
    /// picture, for blocks which are not skipped.
    eobs: Vec<u16>,
    /// Coefficients of transform blocks that have any. The rest is zero, as
    /// transforms clear what they use.
    values: Vec<i32>,
    used: usize,
}
/// How far the log was used.
#[derive(Default, Clone, Copy)]
pub struct Mark {
    eob: usize,
    value: usize,
}
impl Log {
    /// Forget everything, after an error also what was not transformed.
    pub fn clear(&mut self) {
        self.blocks.clear();
        self.eobs.clear();
        self.values.clear();
        self.used = 0;
    }
    /// Start again after all blocks were reconstructed.
    pub fn rewind(&mut self) {
        self.blocks.clear();
        self.eobs.clear();
        self.used = 0;
    }
    /// Make room for a superblock in 4:4:4.
    pub fn grow(&mut self) {
        let need = self.used + 3 * 4096 + 1024;
        if self.values.len() < need {
            self.values
                .resize(need.next_power_of_two().min(need + (1 << 20)), 0);
        }
    }
}
/// The size of a block in one plane and of its transforms, in units of 4
/// samples and as a logarithm.
fn shape(h: &Header, m: &Mi, plane: usize) -> (usize, usize, usize) {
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
    (bw, bh, tx)
}
/// Intra mode of a transform block, given its place in the block.
fn mode(m: &Mi, plane: usize, x: usize, y: usize) -> u8 {
    if plane > 0 {
        m.uv_mode
    } else if m.size < BLOCK_8X8 {
        m.modes[2 * y + x]
    } else {
        m.mode
    }
}
/// Transform of a block.
fn kind(h: &Header, m: &Mi, plane: usize, tx: usize, x: usize, y: usize) -> usize {
    if !m.inter() && plane == 0 && tx < 3 && !h.modes.lossless {
        KINDS[mode(m, plane, x, y) as usize] as usize
    } else {
        0
    }
}
/// Decode the residual of a block. Returns whether it has any.
pub fn parse(t: &mut Tile, m: &Mi, row: usize, col: usize) -> bool {
    let h = t.h;
    if m.skip {
        for p in 0..3 {
            clear(t, m, p, row, col);
        }
        return false;
    }
    let first = t.w.log.eobs.len();
    let mut any = false;
    for plane in 0..3 {
        let (sx, sy) = h.format.sub(plane);
        let (bw, bh, tx) = shape(h, m, plane);
        let n = 1 << tx;
        // In units of 4 samples.
        let (x0, y0) = ((col * 2) >> sx, (row * 2) >> sy);
        let (cols, rows) = ((h.cols * 2) >> sx, (h.rows * 2) >> sy);
        for y in (0..bh).step_by(n) {
            for x in (0..bw).step_by(n) {
                let (px, py) = (x0 + x, y0 + y);
                let mut eob = 0;
                if px < cols && py < rows {
                    let kind = kind(h, m, plane, tx, x, y);

                    let block = Transform {
                        plane,
                        tx,
                        kind,
                        at: [px, py & (15 >> sy)],
                    };
                    eob = tokens(t, m, block);
                    t.w.log.eobs.push(eob as u16);
                    if eob > 0 {
                        any = true;
                        t.w.log.used += 16 * n * n;
                    }
                }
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
    if !any && m.inter() && m.size >= BLOCK_8X8 {
        // The block will be marked as skipped.
        t.w.log.eobs.truncate(first);
    }
    any
}
/// Add the residual of a block, after predicting it when intra coded.
/// `start` is the first column of the tile.
pub fn paint(
    h: &Header,
    planes: &mut [Plane<Writer<u16>>; 3],
    log: &mut Log,
    mark: &mut Mark,
    m: &Mi,
    [row, col]: [usize; 2],
    start: usize,
) {
    let inter = m.inter();
    if inter && m.skip {
        return;
    }
    for (plane, p) in planes.iter_mut().enumerate() {
        let (sx, sy) = h.format.sub(plane);
        let (bw, bh, tx) = shape(h, m, plane);
        let n = 1 << tx;
        let (x0, y0) = ((col * 2) >> sx, (row * 2) >> sy);
        let (cols, rows) = ((h.cols * 2) >> sx, (h.rows * 2) >> sy);
        for y in (0..bh).step_by(n) {
            for x in (0..bw).step_by(n) {
                let (px, py) = (x0 + x, y0 + y);
                if px >= cols || py >= rows {
                    continue;
                }
                if !inter {
                    let place = intra::Place {
                        x: px * 4,
                        y: py * 4,
                        n: 4 * n,
                        left: x > 0 || col > start,
                        right: x + n < bw,
                        limits: [cols * 4, rows * 4],
                    };
                    intra::predict(p, place, mode(m, plane, x, y), h.format.depth);
                }
                if m.skip {
                    continue;
                }
                let eob = log.eobs[mark.eob] as usize;
                mark.eob += 1;
                if eob == 0 {
                    continue;
                }
                let values = &mut log.values[mark.value..][..1024];
                let values = values.try_into().unwrap();
                mark.value += 16 * n * n;
                let stride = p.stride;
                let out = p.from(px * 4, py * 4);
                if h.modes.lossless {
                    transform::walsh(values, out, stride, h.format.depth);
                } else {
                    let kind = kind(h, m, plane, tx, x, y);
                    transform::inverse(values, tx, kind, eob, out, stride, h.format.depth);
                }
            }
        }
    }
}
fn clear(t: &mut Tile, m: &Mi, plane: usize, row: usize, col: usize) {
    let (sx, sy) = t.h.format.sub(plane);
    let w = (WIDE[m.size as usize] as usize * 2) >> sx;
    let h = (HIGH[m.size as usize] as usize * 2) >> sy;
    t.w.above.nonzero[plane][(col * 2) >> sx..][..w].fill(0);
    t.left.nonzero[plane][((row * 2) >> sy) & (15 >> sy)..][..h].fill(0);
}

struct Transform {
    plane: usize,
    tx: usize,
    kind: usize,
    at: [usize; 2],
}
/// Read and scale the coefficients of a transform block. Returns the position
/// after the last one.

fn tokens(t: &mut Tile, m: &Mi, block: Transform) -> usize {
    let Transform {
        plane,
        tx,
        kind,
        at: [x, y],
    } = block;
    let n = 1 << tx;
    let above = t.w.above.nonzero[plane][x..].iter().take(n);
    let above = above.fold(0, |a, b| a | b);
    let left = t.left.nonzero[plane][y..][..n].iter().fold(0, |a, b| a | b);
    let mut ctx = (above + left) as usize;
    let steps = t.h.steps[m.segment as usize & 7][(plane > 0) as usize];
    let base = ((tx * 2 + (plane > 0) as usize) * 2 + m.inter() as usize) * 108;
    let probs: &[u8; 108] = t.probs.coeff[base..][..108].try_into().unwrap();
    let counts: &mut [[u32; 2]; 108] = (&mut t.w.counts.coeff[base..][..108]).try_into().unwrap();
    let scan = &SCANS[tx][if kind == 3 { 0 } else { kind }][..];
    let bands = &BANDS[(tx > 0) as usize];
    let depth = t.h.format.depth;
    let energy = &mut t.w.energy;
    let values = &mut t.w.log.values[t.w.log.used..][..1024];
    let values: &mut [i32; 1024] = values.try_into().unwrap();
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
        let v = ((v as i64 * step as i64) >> (tx == 3) as u32) as i32;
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
        if r.bit(p[4]) { (1, 7) } else { (0, 5) }
    } else if !r.bit(p[5]) {
        if r.bit(p[6]) { (3, 19) } else { (2, 11) }
    } else {
        if r.bit(p[7]) { (5, 67) } else { (4, 35) }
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
