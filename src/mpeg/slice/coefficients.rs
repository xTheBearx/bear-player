//! Decode MPEG block coefficients and add transformed samples to a plane.
use super::*;

fn dc(b: &mut Bits, component: usize, slice: &mut Slice) -> Option<i32> {
    let n = LOOKUP[4 + usize::from(component != 0)].read(b)?;
    let value = &mut slice.dc[component];
    if n != 0 {
        let raw = b.get(n)? as i32;
        *value += if raw < (1 << (n - 1)) {
            raw + 1 - (1 << n)
        } else {
            raw
        };
    }
    Some(*value)
}

fn level(b: &mut Bits, pos: &mut usize, c: usize, second: bool) -> Option<i32> {
    if c != 2048 {
        *pos += c >> 6;
        return Some((c & 63) as i32 * if b.flag()? { -1 } else { 1 });
    }
    *pos += b.get(6)?;
    if second {
        let v = b.get(12)? as i32;
        return Some((v ^ 2048) - 2048);
    }
    Some(match b.get(8)? {
        0 => b.get(8)? as i32,
        128 => b.get(8)? as i32 - 256,
        x => x as i8 as i32,
    })
}

fn dequantize(level: i32, quant: i32, intra: bool, second: bool) -> i32 {
    let offset = if intra { 0 } else { level.signum() };
    let mut v = (level * 2 + offset) * quant / 32;
    if !second && v & 1 == 0 {
        v -= v.signum()
    }
    v.clamp(-2048, 2047)
}

fn code(b: &mut Bits, pos: usize, book: &Lookup) -> Option<usize> {
    if pos == 0 && b.peek(1) != 0 {
        b.skip(1)?;
        Some(1)
    } else {
        book.read(b)
    }
}

impl Coded<'_> {
    fn block(
        &self,
        bits: &mut Bits,
        intra: bool,
        component: usize,
        slice: &mut Slice,
    ) -> Option<()> {
        slice.coef = [0; 64];
        if intra {
            let value = dc(bits, component, slice)?;
            let shifted = value << (3 - self.p.precision);
            slice.coef[0] = shifted.clamp(-2048, 2047);
        }
        let chroma = component > 0 && self.s.chroma > 1;
        let index = usize::from(!intra) + 2 * usize::from(chroma);
        self.ac_coefficients(bits, intra, index, slice)
    }

    fn ac_coefficients(
        &self,
        b: &mut Bits,
        intra: bool,
        matrix_index: usize,
        s: &mut Slice,
    ) -> Option<()> {
        let matrix = &self.matrix[matrix_index];
        let scan = if self.p.alternate { &ALT } else { &Z };
        let book = &LOOKUP[usize::from(intra && self.p.table)];
        let mut parity = s.coef[0];
        let mut pos = usize::from(intra);
        loop {
            let c = code(b, pos, book)?;
            if c == 0 {
                break;
            }
            let level = level(b, &mut pos, c, self.s.second)?;
            let i = *scan.get(pos)?;
            let v = dequantize(level, matrix[i] * s.q, intra, self.s.second);
            s.coef[i] = v;
            parity ^= v;
            pos += 1;
        }
        if self.s.second && parity & 1 == 0 {
            s.coef[63] ^= 1
        }
        Some(())
    }

    pub(super) fn residual(
        &self,
        current: &mut Current,
        b: &mut Bits,
        slice: &mut Slice,
        mb: &Macroblock,
    ) -> Option<()> {
        let blocks = [6, 8, 12][self.s.chroma - 1];
        let pattern = pattern(b, blocks, mb)?;
        for j in (0..blocks).filter(|j| pattern >> (blocks - 1 - j) & 1 != 0) {
            let component = if j < 4 { 0 } else { 1 + (j & 1) };
            self.block(b, mb.intra, component, slice)?;
            idct::inverse(&mut slice.coef);
            let stride = current.strides[component];
            let shifts = if j < 4 { (0, 0) } else { self.s.shifts() };
            let (first, step) = mb.position(slice, j, stride, shifts);
            let plane = &mut current.planes[component][first..];
            write(plane, step, &slice.coef, mb.intra);
        }
        Some(())
    }
}

fn write(plane: &mut [u8], step: usize, coef: &[i32; 64], intra: bool) {
    for (j, c) in coef.as_chunks::<8>().0.iter().enumerate() {
        for (v, &c) in plane[j * step..][..8].iter_mut().zip(c) {
            let prior = if intra { 0 } else { *v as i32 };
            *v = (c + prior).clamp(0, 255) as u8
        }
    }
}

fn pattern(b: &mut Bits, blocks: usize, mb: &Macroblock) -> Option<usize> {
    if mb.mode & 2 == 0 {
        return Some(if mb.intra { (1 << blocks) - 1 } else { 0 });
    }
    // Zero is only useful when more chroma blocks follow.
    let v = if b.peek(9) == 1 {
        b.skip(9)?;
        0
    } else {
        LOOKUP[2].read(b)?
    };
    Some(v << (blocks - 6) | b.get(blocks - 6)?)
}

impl Macroblock {
    fn position(
        &self,
        slice: &Slice,
        j: usize,
        stride: usize,
        (sx, sy): (usize, usize),
    ) -> (usize, usize) {
        let (bx, by) = if j < 4 {
            (j & 1, j >> 1)
        } else {
            (j >> 3, j >> 1 & 1)
        };
        let (mut first, mut step) = if slice.field {
            (slice.own * stride, 2 * stride)
        } else {
            (0, stride)
        };
        let (x, y) = self.place;
        first += ((y * 16) >> sy) * step + ((x * 16) >> sx) + 8 * bx;
        if self.interlaced && sy == 0 {
            first += by * step;
            step *= 2
        } else {
            first += 8 * by * step
        }
        (first, step)
    }
}

#[test]
fn escape_levels_consume_the_declared_width_and_signed_extensions() {
    for (input, second, expected, used) in [
        ([0x08, 0x00, 0x14], false, 5, 22),
        ([0x0a, 0x03, 0xfc], false, -1, 22),
        ([0x0b, 0xfc, 0x00], false, -1, 14),
        ([0x0a, 0x00, 0x00], true, -2048, 18),
    ] {
        let mut b = Bits::new(&input);
        let mut pos = 1;
        assert_eq!(level(&mut b, &mut pos, 2048, second), Some(expected));
        assert_eq!((pos, b.pos), (3, used));
    }
}
