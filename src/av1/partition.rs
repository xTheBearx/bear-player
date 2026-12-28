// Decode in raster order within each split: the next decision can depend
// on dimensions of the block just reconstructed.
use super::{Symbols, tables::PART};
#[derive(Default, Clone)]
pub(super) struct Context {
    pub mode: usize,
    pub intra: bool,
    pub smooth: bool,
    pub width: usize,
    pub height: usize,
    pub skip: bool,
    pub palette: [Vec<u16>; 2],
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Block {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}
#[derive(Clone)]
pub(super) struct Tree {
    cdf: [[[usize; 11]; 4]; 4],
    large: [[usize; 9]; 4],
    stack: Vec<(Block, bool)>,
}
impl Default for Tree {
    fn default() -> Self {
        Self {
            cdf: PART,
            large: super::tables::LARGE,
            stack: vec![],
        }
    }
}
impl Tree {
    pub fn root(&mut self, x: usize, y: usize, sb: usize) {
        self.stack.push((Block { x, y, w: sb, h: sb }, true))
    }
    pub fn next(
        &mut self,
        s: &mut Symbols,
        above: &[Context],
        left: &[Context],
        width: usize,
        height: usize,
    ) -> Option<Option<Block>> {
        while let Some((b, split)) = self.stack.pop() {
            let Block { x, y, w, h: _ } = b;
            if x >= width || y >= height {
                continue;
            }
            if !split || w == 4 {
                return Some(Some(b));
            }
            let half = w / 2;
            let q = w / 4;
            let ctx = usize::from(y != 0 && above[x / 4].width < w)
                + 2 * usize::from(x != 0 && left[(y / 4) % left.len()].height < w);
            let row = if w == 128 {
                &mut self.large[ctx][..]
            } else {
                &mut self.cdf[w.ilog2() as usize - 3][ctx][..if w == 8 { 5 } else { 11 }]
            };
            let kind = match (x + half < width, y + half < height) {
                (true, true) => s.read(row)?,
                (false, false) => 3,
                (cols, _) => {
                    let group = if cols {
                        [2, 3, 4, 6, 7, 9]
                    } else {
                        [1, 3, 4, 5, 6, 8]
                    };
                    let prob = group
                        .into_iter()
                        .take(if w == 128 { 5 } else { 6 })
                        .map(|v| row[v] - row[v - 1])
                        .sum::<usize>();
                    if s.read(&mut [32768 - prob, 32768, 0])? != 0 {
                        3
                    } else if cols {
                        1
                    } else {
                        2
                    }
                }
            };
            let mut push = |dx, dy, w, h| {
                self.stack.push((
                    Block {
                        x: x + dx,
                        y: y + dy,
                        w,
                        h,
                    },
                    kind == 3,
                ))
            };
            match kind {
                0 => return Some(Some(b)),
                1 => {
                    push(0, half, w, half);
                    push(0, 0, w, half)
                }
                2 => {
                    push(half, 0, half, w);
                    push(0, 0, half, w)
                }
                3 => {
                    for dy in [half, 0] {
                        for dx in [half, 0] {
                            push(dx, dy, half, half)
                        }
                    }
                }
                4 => {
                    push(0, half, w, half);
                    push(half, 0, half, half);
                    push(0, 0, half, half)
                }
                5 => {
                    push(half, half, half, half);
                    push(0, half, half, half);
                    push(0, 0, w, half)
                }
                6 => {
                    push(half, 0, half, w);
                    push(0, half, half, half);
                    push(0, 0, half, half)
                }
                7 => {
                    push(half, half, half, half);
                    push(half, 0, half, half);
                    push(0, 0, half, w)
                }
                8 => {
                    for k in (0..4).rev() {
                        push(0, k * q, w, q)
                    }
                }
                9 => {
                    for k in (0..4).rev() {
                        push(k * q, 0, q, w)
                    }
                }
                _ => return None,
            }
        }
        Some(None)
    }
}
impl Tree {
    pub(super) fn reset_counts(&mut self) {
        for (i, rows) in self.cdf.iter_mut().enumerate() {
            for row in rows {
                row[if i == 0 { 4 } else { 10 }] = 0
            }
        }
        for row in &mut self.large {
            row[8] = 0
        }
    }
}
