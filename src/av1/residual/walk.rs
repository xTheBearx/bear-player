//! Transform block traversal and clipping to the coded picture.
use super::*;

/// Place of a transform block.
#[derive(Clone, Copy)]
pub struct Spot {
    pub plane: usize,
    pub x: usize,
    pub y: usize,
    pub tx: usize,
    /// Whether the block lies at the left and upper edges of the prediction
    /// block.
    pub first: [bool; 2],
}
/// The transform blocks of a block.
pub struct Walk<'a> {
    pub s: &'a Sequence,
    pub h: &'a Header,
    pub inter_tx: &'a [u8],
    pub stride: usize,
}
impl Walk<'_> {
    fn sub(&self, plane: usize) -> (usize, usize) {
        if plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        }
    }
    /// Transform size of a chroma block.
    fn chroma_tx(&self, size: usize) -> usize {
        let size = SUBSAMPLED_SIZE[size][self.s.sx][self.s.sy] as usize;
        let tx = MAX_TX[size] as usize;
        match (TX_WIDTH_LOG2[tx], TX_HEIGHT_LOG2[tx]) {
            (4, 6) => 9,
            (6, 4) => 10,
            (6, _) | (_, 6) => 3,
            _ => tx,
        }
    }
    /// Visit those inside the picture in coding order.
    #[inline(always)]
    pub fn each(&self, b: &Block, mut f: impl FnMut(Spot)) {
        let size = b.mi.size as usize;

        let (w4, h4) = (b.w4, b.h4);
        let (lossless, chroma) = (b.lossless, b.chroma);
        let chunk = if w4 > 16 || h4 > 16 {
            BLOCK_64X64
        } else {
            size
        };
        let uv = if lossless || !chroma {
            0
        } else {
            self.chroma_tx(size)
        };
        for cy in (0..h4).step_by(16) {
            for cx in (0..w4).step_by(16) {
                for plane in 0..1 + 2 * chroma as usize {
                    self.plane_chunk(b, (plane, chunk, uv), [cx, cy], &mut f);
                }
            }
        }
    }
    #[inline(always)]
    fn plane_chunk(
        &self,
        b: &Block,
        (plane, chunk, uv): (usize, usize, usize),
        [cx, cy]: [usize; 2],
        f: &mut impl FnMut(Spot),
    ) {
        let (sx, sy) = self.sub(plane);
        let area = SUBSAMPLED_SIZE[chunk][sx][sy] as usize;
        let (w, h) = (MI_W[area] as usize, MI_H[area] as usize);
        let x0 = ((b.col + cx) >> sx) * 4;
        let y0 = ((b.row + cy) >> sy) * 4;
        if b.mi.inter && !b.lossless && plane == 0 {
            self.tree((x0, y0), (w * 4, h * 4), f);
            return;
        }
        let tx = match (b.lossless, plane) {
            (true, _) => 0,
            (_, 0) => b.tx,
            _ => uv,
        };
        let start = Spot {
            plane,
            tx,
            x: x0,
            y: y0,
            first: [cx >> sx == 0, cy >> sy == 0],
        };
        self.uniform(start, (w, h), (sx, sy), f);
    }
    #[inline(always)]
    fn uniform(
        &self,
        start: Spot,
        (w, h): (usize, usize),
        (sx, sy): (usize, usize),
        f: &mut impl FnMut(Spot),
    ) {
        let (plane, tx, first) = (start.plane, start.tx, start.first);
        let (tw, th) = (1 << TX_WIDTH_LOG2[tx] >> 2, 1 << TX_HEIGHT_LOG2[tx] >> 2);
        for y in (0..h).step_by(th) {
            for x in (0..w).step_by(tw) {
                let spot = Spot {
                    plane,
                    x: start.x + x * 4,
                    y: start.y + y * 4,
                    tx,
                    first: [x == 0 && first[0], y == 0 && first[1]],
                };
                let right = (self.h.mi_cols * 4) >> sx;
                if spot.x < right && spot.y < (self.h.mi_rows * 4) >> sy {
                    f(spot)
                }
            }
        }
    }
    fn tree(&self, (x, y): (usize, usize), (w, h): (usize, usize), f: &mut impl FnMut(Spot)) {
        if x >= self.h.mi_cols * 4 || y >= self.h.mi_rows * 4 {
            return;
        }
        let tx = self.inter_tx[y / 4 * self.stride + x / 4] as usize;
        if w <= 1 << TX_WIDTH_LOG2[tx] && h <= 1 << TX_HEIGHT_LOG2[tx] {
            f(Spot {
                plane: 0,
                x,
                y,
                tx: tx_size(w, h),
                first: [false; 2],
            });
            return;
        }
        let (pw, ph) = (
            if w >= h { w / 2 } else { w },
            if h >= w { h / 2 } else { h },
        );
        for dy in (0..h).step_by(ph) {
            for dx in (0..w).step_by(pw) {
                self.tree((x + dx, y + dy), (pw, ph), f);
            }
        }
    }
}
#[cfg(test)]
fn cropped_order() -> Vec<[usize; 3]> {
    let s = Sequence {
        sx: 1,
        sy: 1,
        ..Sequence::default()
    };
    let h = Header {
        mi_cols: 2,
        mi_rows: 2,
        ..Header::default()
    };
    let walk = Walk {
        s: &s,
        h: &h,
        inter_tx: &[],
        stride: 0,
    };
    let mut b = Block::new();
    b.mi.size = BLOCK_64X64 as u8;
    b.lossless = true;
    b.chroma = true;
    (b.w4, b.h4) = (16, 16);
    let mut order = vec![];
    walk.each(&b, |spot| {
        assert_eq!(spot.tx, 0);
        assert_eq!(spot.first, [spot.x == 0, spot.y == 0]);
        order.push([spot.plane, spot.x, spot.y]);
    });
    order
}
#[test]
fn cropped_lossless_walk_keeps_coding_order_before_chroma() {
    let order = cropped_order();
    assert_eq!(
        order,
        [
            [0, 0, 0],
            [0, 4, 0],
            [0, 0, 4],
            [0, 4, 4],
            [1, 0, 0],
            [2, 0, 0]
        ]
    );
}
