//! AV1 sections 5.11 and 7.10.2. Integer displacement vectors for screen content.
use super::{Symbols, partition::Block};
type Vector = [i32; 2]; // row, column in luma pixels
#[derive(Default, Clone, Copy)]
struct Cell {
    size: [u8; 2],
    vector: Vector,
}
pub(super) struct CopyModel {
    width: usize,
    grid: Vec<Cell>,
    enabled: [usize; 3],
    joint: [usize; 5],
    sign: [[usize; 3]; 2],
    class: [[usize; 12]; 2],
    small: [[usize; 3]; 2],
    bits: [[[usize; 3]; 10]; 2],
}
impl CopyModel {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width: width / 4,
            grid: vec![Cell::default(); width * height / 16],
            enabled: [30531, 32768, 0],
            joint: [4096, 11264, 19328, 32768, 0],
            sign: [[16384, 32768, 0]; 2],
            class: [[
                28672, 30976, 31858, 32320, 32551, 32656, 32740, 32757, 32762, 32767, 32768, 0,
            ]; 2],
            small: [[216 * 128, 32768, 0]; 2],
            bits: [[136, 140, 148, 160, 176, 192, 224, 234, 234, 240].map(|v| [v * 128, 32768, 0]);
                2],
        }
    }
    fn component(&mut self, s: &mut Symbols, i: usize) -> Option<i32> {
        let negative = s.read(&mut self.sign[i])? != 0;
        let class = s.read(&mut self.class[i])?;
        let mut value = if class == 0 {
            s.read(&mut self.small[i])?
        } else {
            1 << class
        };
        for j in 0..class {
            value += s.read(&mut self.bits[i][j])? << j;
        }
        Some((value as i32 + 1) * if negative { -1 } else { 1 })
    }
    fn predictor(&self, b: Block, sb: usize) -> Vector {
        let (x, y, w, h) = (b.x / 4, b.y / 4, b.w / 4, b.h / 4);
        let cell = |x: usize, y: usize| {
            if x < self.width && y < self.grid.len() / self.width {
                self.grid[y * self.width + x]
            } else {
                Cell::default()
            }
        };
        let mut stack: Vec<(Vector, usize)> = Vec::with_capacity(8);
        let mut add = |c: Cell, weight: usize| {
            if c.vector == [0; 2] {
                return;
            }
            if let Some(entry) = stack.iter_mut().find(|e| e.0 == c.vector) {
                entry.1 += weight % 1024
            } else if stack.len() < 8 {
                stack.push((c.vector, weight))
            }
        };
        // The immediate neighbours rank ahead of any of the outer ring.
        for distance in [1, 3, 5] {
            for axis in 0..2 {
                let length = [w, h][axis];
                if distance == 5 && [h, w][axis] == 1 {
                    continue;
                }
                let far = distance > 1;
                let mut i = 0;
                while i < length.min(16) {
                    let across = |a: usize| if far { a | 1 } else { a };
                    let back = |a: usize| (a + if far { a & 1 } else { 0 }).wrapping_sub(distance);
                    let c = if axis == 0 {
                        cell(across(x) + i, back(y))
                    } else {
                        cell(back(x), across(y) + i)
                    };
                    if c.size[axis] == 0 {
                        break;
                    }
                    let len = length.min(c.size[axis] as usize).max(if length >= 16 {
                        4
                    } else if far {
                        2
                    } else {
                        1
                    });
                    add(c, len * 2 + if far { 0 } else { 1024 });
                    i += len;
                }
            }
            if distance == 1 && y > 0 {
                if w.max(h) <= 16 {
                    add(cell(x + w, y - 1), 1028)
                }
                if x > 0 {
                    add(cell(x - 1, y - 1), 4)
                }
            }
        }
        stack
            .into_iter()
            .rev()
            .max_by_key(|e| e.1)
            .map(|e| e.0)
            .unwrap_or(if b.y < sb {
                [0, -(sb as i32 + 256)]
            } else {
                [-(sb as i32), 0]
            })
    }
    // A copy must be outside the four-column decoder delay and behind
    // the superblock wavefront, even for a decoder running sequentially.
    fn valid(&self, b: Block, sb: usize, mv: Vector) -> bool {
        let sx = b.x as i32 + mv[1];
        let sy = b.y as i32 + mv[0];
        if sx < if b.w < 8 { 4 } else { 0 } || sy < if b.h < 8 { 4 } else { 0 } {
            return false;
        }
        let right = sx as usize + b.w;
        let bottom = sy as usize + b.h;
        if right > self.width * 4 || bottom > self.grid.len() / self.width * 4 {
            return false;
        }
        let cols = self.width.div_ceil(16);
        let (row, col) = (b.y / sb, b.x / 64);
        let (r, c) = ((bottom - 1) / sb, (right - 1) / 64);
        r <= row
            && r * cols + c + 4 < row * cols + col
            && c + 4 < col + (5 + usize::from(sb == 128)) * (row - r)
    }
    pub fn read(&mut self, s: &mut Symbols, b: Block, sb: usize) -> Option<Option<Vector>> {
        let v = if s.read(&mut self.enabled)? != 0 {
            let mut mv = self.predictor(b, sb);
            let joint = s.read(&mut self.joint)?;
            for i in 0..2 {
                if joint & (2 >> i) != 0 {
                    mv[i] += self.component(s, i)?
                }
            }
            if !self.valid(b, sb, mv) {
                return None;
            }
            Some(mv)
        } else {
            None
        };
        let c = Cell {
            size: [(b.w / 4) as u8, (b.h / 4) as u8],
            vector: v.unwrap_or_default(),
        };
        for row in b.y / 4..((b.y + b.h) / 4).min(self.grid.len() / self.width) {
            let start = row * self.width;
            self.grid[start + b.x / 4..start + ((b.x + b.w) / 4).min(self.width)].fill(c)
        }
        Some(v)
    }
}
pub(super) fn predict(
    out: &[u16],
    done: &[bool],
    w: usize,
    x: usize,
    y: usize,
    p: usize,
    v: Vector,
) -> Option<[i32; 16]> {
    let x = x.checked_add_signed((v[1] >> p) as isize)?;
    let y = y.checked_add_signed((v[0] >> p) as isize)?;
    let dx = v[1] as usize & p;
    let dy = v[0] as usize & p;
    if x + 4 + dx > w || y + 4 + dy > done.len() * 16 / w {
        return None;
    }
    for r in y / 4..=(y + 3 + dy) / 4 {
        for c in x / 4..=(x + 3 + dx) / 4 {
            if !done[r * (w / 4) + c] {
                return None;
            }
        }
    }
    Some(std::array::from_fn(|i| {
        let k = (y + i / 4) * w + x + i % 4;
        let sample = |j: usize| out[j] as i32;
        (sample(k) + sample(k + dx) + sample(k + w * dy) + sample(k + w * dy + dx) + 2) >> 2
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tile_delay_and_wavefront() {
        let m = CopyModel::new(1024, 128);
        let b = Block {
            x: 320,
            y: 0,
            w: 64,
            h: 64,
        };
        assert!(m.valid(b, 64, [0, -320]));
        assert!(!m.valid(b, 64, [0, -319]));
        assert!(!m.valid(b, 64, [0, -321]));
        let b = Block { x: 0, y: 64, ..b };
        assert!(m.valid(b, 64, [-64, 0]));
        assert!(!m.valid(b, 64, [-64, 64]));
    }
    #[test]
    fn odd_chroma_displacements_require_all_source_samples() {
        let data: Vec<u16> = (0..64).collect();
        assert_eq!(
            predict(&data, &[true; 4], 8, 0, 0, 1, [1, 1]).unwrap()[0],
            5
        );
        assert_eq!(
            predict(&data, &[true; 4], 8, 4, 4, 1, [-1, -1]).unwrap()[0],
            32
        );
        assert!(predict(&data, &[true, true, true, false], 8, 0, 0, 1, [1, 1]).is_none());
        assert!(predict(&data, &[true; 4], 8, 0, 0, 1, [0, -1]).is_none());
    }
}
