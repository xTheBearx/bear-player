// Progressive VC-1, SMPTE ST 421 sections 6, 7.1, 8.1 and Annex A.
// The legacy WMV decoder shares prefix codes, but the integer transform,
// quantizers, boundary predictors and sequence syntax differ.
use super::{Bits, Escape, FROM_LEFT, FROM_TOP, Neighbor, SCAN, table};

#[derive(Clone, Copy)]
pub(crate) struct Sequence {
    quantizer: usize,
    interp: bool,
    bframes: bool,
    extended: bool,
    range: bool,
    multires: bool,
    overlap: bool,
}
impl Sequence {
    pub(crate) fn wmv3(header: &[u8]) -> Option<Self> {
        let mut b = Bits::new(header);
        if b.get(2)? > 1 || b.get(2)? != 0 {
            return None;
        }
        b.skip(8)?;
        if b.flag()? || b.flag()? {
            return None;
        } // loop filter, reserved
        let multires = b.flag()?;
        if !b.flag()? {
            return None;
        }
        b.skip(1)?;
        let extended = b.flag()?;
        b.skip(3)?;
        if b.flag()? {
            return None;
        }
        let overlap = b.flag()?;
        if b.flag()? {
            return None;
        }
        let range = b.flag()?;
        let bframes = b.get(3)? != 0;
        let quantizer = b.get(2)?;
        let interp = b.flag()?;
        if !b.flag()? {
            return None;
        }
        Some(Self {
            quantizer,
            interp,
            bframes,
            extended,
            range,
            multires,
            overlap,
        })
    }
    pub(crate) fn decode(&self, data: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
        if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
            return None;
        }
        let mut b = Bits::new(data);
        b.skip(2 + self.interp as usize)?;
        if self.range && b.flag()? || b.flag()? || self.bframes && !b.flag()? {
            return None;
        }
        b.skip(7)?;
        let index = b.get(5)?;
        if index == 0 {
            return None;
        }
        let half = index <= 8 && b.flag()?;
        let uniform = match self.quantizer {
            0 => index <= 8,
            1 => b.flag()?,
            2 => false,
            _ => true,
        };
        let q = if self.quantizer == 0 {
            [
                0, 1, 2, 3, 4, 5, 6, 7, 8, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20,
                21, 22, 23, 24, 25, 27, 29, 31,
            ][index]
        } else {
            index
        };
        if self.overlap && q >= 9 {
            return None;
        }
        if self.extended {
            for _ in 0..3 {
                if !b.flag()? {
                    break;
                }
            }
        }
        if self.multires && b.get(2)? != 0 {
            return None;
        }
        let chroma = table(&mut b)?;
        let luma = table(&mut b)?;
        let dc = 92 + 2 * b.get(1)?;
        let step = match q {
            1 | 2 => 2 * q,
            3 | 4 => 8,
            _ => q / 2 + 6,
        } as i32;
        let default = Neighbor {
            dc: (1024 + step / 2) / step,
            coded: false,
            edges: [[0; 7]; 2],
        };
        let mut planes = [
            Plane::new(w, h, default),
            Plane::new(w.div_ceil(2), h.div_ceil(2), default),
            Plane::new(w.div_ceil(2), h.div_ceil(2), default),
        ];
        let mut escape = Escape::default();
        for my in 0..h.div_ceil(16) {
            for mx in 0..w.div_ceil(16) {
                let cbp = b.code(91)?;
                let ac = b.flag()?;
                for j in 0..6 {
                    let color = j >= 4;
                    let (plane, x, y) = if color {
                        (&mut planes[j - 3], mx, my)
                    } else {
                        (&mut planes[0], 2 * mx + j % 2, 2 * my + j / 2)
                    };
                    let row = plane.stride;
                    let pos = (if color { 1 } else { 1 + j / 2 }) * row + x + 1;
                    let [left, diag, top] =
                        [pos - 1, pos - row - 1, pos - row].map(|k| plane.blocks[k]);
                    let above = (left.dc - diag.dc).abs() < (diag.dc - top.dc).abs();
                    let pred = if above { top } else { left };
                    let mut coded = cbp & (32 >> j) != 0;
                    if !color {
                        coded ^= if left.coded == diag.coded {
                            top.coded
                        } else {
                            left.coded
                        }
                    }
                    let mut delta = b.code(dc + color as usize)?;
                    if delta != 0 {
                        let extra = 3usize.saturating_sub(q);
                        delta = if delta == 119 {
                            b.get(8 + extra)?
                        } else {
                            ((delta - 1) << extra) + 1 + b.get(extra)?
                        };
                    }
                    let d = pred.dc
                        + if delta != 0 && b.flag()? {
                            -(delta as i32)
                        } else {
                            delta as i32
                        };
                    let mut block = Neighbor {
                        dc: d,
                        coded,
                        ..default
                    };
                    let mut a = [0i32; 64];
                    if coded {
                        let selector = if color { chroma } else { luma };
                        if index <= 8 && selector == 0 {
                            return None;
                        }
                        let book = 96 + selector * 2 + color as usize;
                        let scan = if !ac {
                            &SCAN
                        } else if above {
                            &FROM_TOP
                        } else {
                            &FROM_LEFT
                        };
                        let mut k = 1;
                        loop {
                            let (last, run, v) = escape.read(&mut b, book, q)?;
                            k += run;
                            a[*scan.get(k)?] = v;
                            if last {
                                break;
                            }
                            k += 1;
                        }
                    }
                    for i in 1..8 {
                        if ac {
                            a[if above { i } else { i * 8 }] += pred.edges[above as usize][i - 1]
                        }
                        block.edges[0][i - 1] = a[i * 8];
                        block.edges[1][i - 1] = a[i];
                    }
                    plane.blocks[pos] = block;
                    for v in &mut a {
                        *v = *v * (2 * q as i32 + half as i32)
                            + if uniform { 0 } else { v.signum() * q as i32 };
                    }
                    a[0] = d * step;
                    if a.iter().any(|v| !(-2048..=2047).contains(v)) {
                        return None;
                    }
                    plane.write(x, y, inverse(a));
                }
            }
            for (c, p) in planes.iter_mut().enumerate() {
                let start = if c == 0 { 2 * p.stride } else { p.stride };
                p.blocks.copy_within(start..start + p.stride, 0);
            }
        }
        if b.end - b.pos >= 8 {
            return None;
        }
        Some(planes.into_iter().flat_map(|p| p.bytes).collect())
    }
}
struct Plane {
    bytes: Vec<u8>,
    w: usize,
    h: usize,
    stride: usize,
    blocks: Vec<Neighbor>,
}
impl Plane {
    fn new(w: usize, h: usize, empty: Neighbor) -> Self {
        let stride = 1 + w.next_multiple_of(16) / 8;
        Self {
            bytes: vec![0; w * h],
            w,
            h,
            stride,
            blocks: vec![empty; 3 * stride],
        }
    }
    fn write(&mut self, x: usize, y: usize, a: [i32; 64]) {
        for r in 0..8.min(self.h.saturating_sub(y * 8)) {
            for c in 0..8.min(self.w.saturating_sub(x * 8)) {
                self.bytes[(8 * y + r) * self.w + 8 * x + c] = a[8 * r + c].clamp(0, 255) as u8;
            }
        }
    }
}
fn inverse(a: [i32; 64]) -> [i32; 64] {
    const ROWS: [[i32; 8]; 4] = [
        [12, 16, 16, 15, 12, 9, 6, 4],
        [12, 15, 6, -4, -12, -16, -16, -9],
        [12, 9, -6, -16, -12, 4, 16, 15],
        [12, 4, -16, -9, 12, 15, -6, -16],
    ];
    let pass = |input: [i32; 64], vertical: bool| {
        std::array::from_fn(|i| {
            let x = i / 8;
            let mut sum = if vertical { 64 + (x >= 4) as i32 } else { 4 };
            for k in 0..8 {
                let weight = ROWS[x.min(7 - x)][k];
                sum += input[(i % 8) * 8 + k]
                    * if x >= 4 && k % 2 == 1 {
                        -weight
                    } else {
                        weight
                    };
            }
            sum >> if vertical { 7 } else { 3 }
        })
    };
    pass(pass(a, false), true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vertical_ac_and_rejection() {
        let seq = Sequence::wmv3(&[0x46, 0xa1, 0x80, 0x0d]).unwrap();
        let data = [0, 12, 242, 168, 51, 112, 16, 224];
        let frame = seq.decode(&data, 16, 16).unwrap();
        assert_eq!(frame[0], 180);
        assert_eq!(frame[7 * 16], 108);
        assert!(seq.decode(&data[..6], 16, 16).is_none());
        assert!(seq.decode(&[0x20, 0, 0, 0], 16, 16).is_none());
        assert!(Sequence::wmv3(&[0x46, 0xa1]).is_none());
        assert!(Sequence::wmv3(&[0xc6, 0xa1, 0x80, 0x0d]).is_none());
    }
}
