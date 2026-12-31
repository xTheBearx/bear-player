//! Coefficients and reconstruction (sections 6.4.21 to 6.4.26 and 8.6).
use super::block::{Mi, Tile};
use super::header::Header;
use super::probs::bit;
use super::tables::*;
use super::{intra, transform};
use crate::planar::Plane;
use crate::pool::Writer;
use std::sync::LazyLock;
mod tokens;
use tokens::tokens;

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

struct Grid {
    plane: usize,
    tx: usize,
    sy: usize,
    origin: [usize; 2],
    size: [usize; 2],
    limits: [usize; 2],
}
impl Grid {
    fn new(h: &Header, m: &Mi, plane: usize, [row, col]: [usize; 2]) -> Self {
        let (sx, sy) = h.format.sub(plane);
        let (bw, bh, tx) = shape(h, m, plane);
        // In units of 4 samples.
        let (x0, y0) = ((col * 2) >> sx, (row * 2) >> sy);
        let (cols, rows) = ((h.cols * 2) >> sx, (h.rows * 2) >> sy);

        Self {
            plane,
            tx,
            sy,
            origin: [x0, y0],
            size: [bw, bh],
            limits: [cols, rows],
        }
    }
    fn each(&self, mut apply: impl FnMut([usize; 2], [usize; 2])) {
        let [bw, bh] = self.size;
        let [x0, y0] = self.origin;
        let n = 1 << self.tx;
        for y in (0..bh).step_by(n) {
            for x in (0..bw).step_by(n) {
                apply([x, y], [x0 + x, y0 + y]);
            }
        }
    }
    /// Transform of a block.
    fn kind(&self, h: &Header, m: &Mi, [x, y]: [usize; 2]) -> usize {
        let (plane, tx) = (self.plane, self.tx);
        if !m.inter() && plane == 0 && tx < 3 && !h.modes.lossless {
            KINDS[mode(m, plane, x, y) as usize] as usize
        } else {
            0
        }
    }

    fn decode(&self, t: &mut Tile, m: &Mi, xy: [usize; 2], [px, py]: [usize; 2]) -> bool {
        let [cols, rows] = self.limits;
        let (plane, tx, sy) = (self.plane, self.tx, self.sy);
        let n = 1 << tx;
        let mut eob = 0;
        if px < cols && py < rows {
            let kind = self.kind(t.h, m, xy);
            let block = Transform {
                plane,
                tx,
                kind,
                at: [px, py & (15 >> sy)],
            };
            eob = tokens(t, m, block);
            t.w.log.eobs.push(eob as u16);
            if eob > 0 {
                t.w.log.used += 16 * n * n;
            }
        }

        self.context(t, [px, py], eob);
        eob > 0
    }
    fn context(&self, t: &mut Tile, [px, py]: [usize; 2], eob: usize) {
        let [cols, rows] = self.limits;
        let (plane, n, sy) = (self.plane, 1usize << self.tx, self.sy);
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

    fn predict(
        &self,
        p: &mut Plane<Writer<u16>>,
        (h, m): (&Header, &Mi),
        ([x, y], [px, py]): ([usize; 2], [usize; 2]),
        left: bool,
    ) {
        let [cols, rows] = self.limits;
        let [bw, _] = self.size;
        let (n, plane) = (1 << self.tx, self.plane);
        let place = intra::Place {
            x: px * 4,
            y: py * 4,
            n: 4 * n,
            left: x > 0 || left,
            right: x + n < bw,
            limits: [cols * 4, rows * 4],
        };
        intra::predict(p, place, mode(m, plane, x, y), h.format.depth);
    }

    fn add(
        &self,
        p: &mut Plane<Writer<u16>>,
        (h, m): (&Header, &Mi),
        (log, mark): (&mut Log, &mut Mark),
        (xy, [px, py]): ([usize; 2], [usize; 2]),
    ) {
        let tx = self.tx;
        let n = 1 << tx;
        let eob = log.eobs[mark.eob] as usize;
        mark.eob += 1;
        if eob == 0 {
            return;
        }
        let values = &mut log.values[mark.value..][..1024];
        let values = values.try_into().unwrap();
        mark.value += 16 * n * n;
        let stride = p.stride;
        let out = p.from(px * 4, py * 4);
        if h.modes.lossless {
            transform::walsh(values, out, stride, h.format.depth);
        } else {
            let kind = self.kind(h, m, xy);
            transform::inverse(values, (tx, kind, eob), (out, stride), h.format.depth);
        }
    }
}
/// Decode the residual of a block. Returns whether it has any.
pub fn parse(t: &mut Tile, m: &Mi, row: usize, col: usize) -> bool {
    let h = t.h;
    if m.skip {
        for p in 0..3 {
            clear(t, m, p, [row, col]);
        }
        return false;
    }
    let first = t.w.log.eobs.len();
    let mut any = false;
    for plane in 0..3 {
        let grid = Grid::new(h, m, plane, [row, col]);
        grid.each(|xy, at| any |= grid.decode(t, m, xy, at));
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
    (h, m): (&Header, &Mi),
    planes: &mut [Plane<Writer<u16>>; 3],

    (log, mark): (&mut Log, &mut Mark),
    ([row, col], start): ([usize; 2], usize),
) {
    let inter = m.inter();
    if inter && m.skip {
        return;
    }
    for (plane, p) in planes.iter_mut().enumerate() {
        let grid = Grid::new(h, m, plane, [row, col]);
        let [cols, rows] = grid.limits;
        grid.each(|xy, at @ [px, py]| {
            if px >= cols || py >= rows {
                return;
            }
            if !inter {
                grid.predict(p, (h, m), (xy, at), col > start);
            }
            if !m.skip {
                grid.add(p, (h, m), (log, mark), (xy, at));
            }
        });
    }
}
fn clear(t: &mut Tile, m: &Mi, plane: usize, [row, col]: [usize; 2]) {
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

#[test]
fn transform_order_traverses_edges_even_when_samples_are_offscreen() {
    let grid = Grid {
        plane: 1,
        tx: 1,
        sy: 1,
        origin: [6, 3],
        size: [4, 4],
        limits: [8, 4],
    };
    let mut cells = vec![];
    grid.each(|xy, at| cells.push((xy, at)));
    assert_eq!(
        cells,
        [
            ([0, 0], [6, 3]),
            ([2, 0], [8, 3]),
            ([0, 2], [6, 5]),
            ([2, 2], [8, 5])
        ]
    );
}
