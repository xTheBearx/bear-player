//! Decode one constant, verbatim, fixed or LPC subframe.
use super::Bits;

impl Bits<'_> {
    pub(super) fn subframe(&mut self, count: usize, width: usize) -> Option<Vec<i64>> {
        let (mode, waste) = self.subframe_type(width)?;
        let w = width - waste;
        let mut v = Vec::new();
        match mode {
            0 => v.resize(count, self.signed(w)?),
            1 => {
                v.reserve(count);
                for _ in 0..count {
                    v.push(self.signed(w)?)
                }
            }
            8..=12 | 32..=63 => {
                v = self.prediction(mode, count, w)?;
            }
            _ => return None,
        }
        if waste > 0 {
            for x in &mut v {
                *x <<= waste
            }
        }
        Some(v)
    }
    fn subframe_type(&mut self, width: usize) -> Option<(usize, usize)> {
        if self.read(1)? != 0 {
            return None;
        }
        let mode = self.read(6)?;
        let waste = if self.read(1)? == 1 {
            1 + self.unary()?
        } else {
            0
        };
        if waste >= width {
            return None;
        }
        Some((mode, waste))
    }
    fn prediction(&mut self, mode: usize, count: usize, w: usize) -> Option<Vec<i64>> {
        let mut v = Vec::with_capacity(count);
        let order = if mode < 32 { mode - 8 } else { mode - 31 };
        if order > count {
            return None;
        }
        for _ in 0..order {
            v.push(self.signed(w)?)
        }
        let (mut coeff, shift) = self.coefficients(mode, order)?;
        self.residual(&mut v, count, order)?;
        // Reversed so that both slices run forward in time.
        coeff[..order].reverse();
        let coeff = &coeff[..order];
        for i in order..count {
            let sum: i64 = coeff
                .iter()
                .zip(&v[i - order..i])
                .fold(0, |s, (a, b)| s.wrapping_add(a.wrapping_mul(*b)));
            v[i] = v[i].wrapping_add(sum >> shift);
        }
        Some(v)
    }
    fn coefficients(&mut self, mode: usize, order: usize) -> Option<([i64; 32], i64)> {
        let mut coeff = [0i64; 32];
        let mut shift = 0;
        if mode < 32 {
            const FIXED: [&[i64]; 5] = [&[], &[1], &[2, -1], &[3, -3, 1], &[4, -6, 4, -1]];
            coeff[..order].copy_from_slice(FIXED[order]);
        } else {
            let precision = self.read(4)? + 1;
            shift = self.signed(5)?;
            if precision > 15 || shift < 0 {
                return None;
            }
            for c in &mut coeff[..order] {
                *c = self.signed(precision)?
            }
        }
        Some((coeff, shift))
    }
    fn residual(&mut self, v: &mut Vec<i64>, count: usize, order: usize) -> Option<()> {
        let k = self.read(2)? + 4;
        if k > 5 {
            return None;
        }
        let parts = 1 << self.read(4)?;
        let size = count / parts;
        if !count.is_multiple_of(parts) || size < order {
            return None;
        }
        for p in 1..=parts {
            let rice = self.read(k)?;
            let left = p * size - v.len();
            if rice == (1 << k) - 1 {
                let n = self.read(5)?;
                for _ in 0..left {
                    v.push(self.signed(n)?)
                }
                continue;
            }
            for _ in 0..left {
                let u = self.rice(rice)?;
                v.push((u >> 1) as i64 ^ -((u & 1) as i64));
            }
        }
        Some(())
    }

    fn rice(&mut self, rice: usize) -> Option<u64> {
        let word = self.peek();
        let z = word.leading_zeros() as usize;
        // Quotient and remainder usually fit one word.
        let u = if z + 1 + rice <= 56 {
            self.skip(z + 1 + rice)?;
            let low = (word << (z + 1)) >> 1 >> (63 - rice);
            (z as u64) << rice | low
        } else {
            (self.unary()? as u64) << rice | self.read(rice)? as u64
        };
        Some(u)
    }
}

#[test]
fn fixed_prediction_with_escaped_residuals_restores_wasted_low_bits() {
    let mut writer = crate::bits::Writer::default();
    writer.put(7, 9).flag(true).flag(true).put(7, 3);
    writer.put(2, 0).put(4, 0).put(4, 15).put(5, 3);
    writer.put(3, 1).put(3, 7).put(3, 0);
    let mut bits = Bits::new(&writer.data);
    assert_eq!(bits.subframe(4, 8), Some(vec![6, 8, 6, 6]));
    assert_eq!(bits.pos, 40);
    assert!(Bits::new(&writer.data[..4]).subframe(4, 8).is_none());
    assert!(Bits::new(&writer.data).subframe(4, 1).is_none());
}
