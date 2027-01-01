//! Entropy syntax for macroblock types, motion differences and quantizers.

use super::*;

impl<'a, 'b, P: Sample> Slice<'a, 'b, P> {
    #[inline(always)]
    pub(super) fn bin(&mut self, i: usize) -> u32 {
        self.e.bin(&mut self.ctx[i])
    }
    /// Count of the left and upper neighbours with a property.
    pub(super) fn around(&self, f: impl Fn(usize) -> bool) -> usize {
        self.s.left.is_some_and(|l| f(l[0])) as usize + self.s.top.is_some_and(f) as usize
    }
    pub(super) fn skip_flag(&mut self) -> bool {
        let n = self.around(|i| self.motion.kind[i] & SKIP == 0);
        self.bin(
            if self.i.header.kind == Kind::B {
                24
            } else {
                11
            } + n,
        ) != 0
    }
    pub(super) fn field_flag(&mut self) -> bool {
        let (w, s) = (self.cols, self.s);
        let pair = (s.y & !1) * w + s.x;
        let known = |i: usize| self.motion.slice[i] == self.own && self.motion.kind[i] & FIELD != 0;
        let n =
            (s.x > 0 && known(pair - 1)) as usize + (pair >= 2 * w && known(pair - 2 * w)) as usize;
        self.bin(70 + n) != 0
    }
    /// Intra macroblock type. `base` is 3 in intra slices.
    fn intra_type(&mut self, base: usize) -> u32 {
        let pure = base == 3;
        let n = if pure {
            self.around(|i| self.motion.kind[i] & NXN == 0 || self.motion.kind[i] & SWITCH != 0)
        } else {
            0
        };
        if self.bin(base + n) == 0 {
            return 0;
        }
        if self.e.terminate() {
            return 25;
        }
        let k = base + if pure { 3 } else { 1 };
        let mut v = 1 + 12 * self.bin(k);
        if self.bin(k + 1) != 0 {
            v += 4 + 4 * self.bin(k + 1 + pure as usize)
        }
        let a = k + 2 + pure as usize;
        v += 2 * self.bin(a);
        v + self.bin(a + pure as usize)
    }
    /// Macroblock type as numbered in tables 7-11, 7-13 and 7-14.
    pub(super) fn mb_type(&mut self) -> u32 {
        let kind = self.i.header.kind;
        if !self.i.pps.cabac {
            return self.r[0].ue();
        }
        match kind {
            Kind::I => self.intra_type(3),
            Kind::Si => {
                let n = self.around(|i| self.motion.kind[i] & SWITCH == 0);
                if self.bin(n) == 0 {
                    0
                } else {
                    1 + self.intra_type(3)
                }
            }
            Kind::P | Kind::Sp => {
                if self.bin(14) != 0 {
                    5 + self.intra_type(17)
                } else if self.bin(15) == 0 {
                    self.bin(16) * 3
                } else {
                    2 - self.bin(17)
                }
            }
            Kind::B => self.b_type(),
        }
    }
    fn b_type(&mut self) -> u32 {
        let n = self.around(|i| self.motion.kind[i] & DIRECT == 0);
        if self.bin(27 + n) == 0 {
            return 0;
        }
        if self.bin(30) == 0 {
            return 1 + self.bin(32);
        }
        let mut v = self.bin(31);
        for _ in 0..3 {
            v = 2 * v + self.bin(32)
        }
        match v {
            0..=7 => 3 + v,
            13 => 23 + self.intra_type(32),
            14 => 11,
            15 => 22,
            _ => 2 * v + self.bin(32) - 4,
        }
    }
    /// Sub-macroblock type, tables 7-17 and 7-18.
    pub(super) fn sub_type(&mut self) -> u32 {
        if !self.i.pps.cabac {
            return self.r[0].ue();
        }
        if self.i.header.kind != Kind::B {
            return if self.bin(21) != 0 {
                0
            } else if self.bin(22) == 0 {
                1
            } else {
                3 - self.bin(23)
            };
        }
        if self.bin(36) == 0 {
            return 0;
        }
        if self.bin(37) == 0 {
            return 1 + self.bin(39);
        }
        let mut v = 3;
        if self.bin(38) != 0 {
            if self.bin(39) != 0 {
                return 11 + self.bin(39);
            }
            v += 4
        }
        v += 2 * self.bin(39);
        v + self.bin(39)
    }
    fn ref_context(&self, l: usize, k: usize, known: &[i8; 4]) -> usize {
        let outer = |mb: usize, b: usize| {
            let far = !self.s.field && self.motion.kind[mb] & FIELD != 0;
            self.grid.direct[mb] >> b & 1 == 0 && self.motion.refs[l][mb][b] >> far as u32 > 0
        };
        let left = if k % 2 == 1 {
            known[k - 1] > 0
        } else {
            self.s.left.is_some_and(|m| {
                let (i, row) = self.s.beside(k / 2, 2);
                outer(m[i], row * 2 + 1)
            })
        };
        let top = if k > 1 {
            known[k - 2] > 0
        } else {
            self.s.top.is_some_and(|m| outer(m, 2 + k))
        };
        54 + left as usize + 2 * top as usize
    }
    /// Reference index of an 8x8 block. `known` holds the indices and direct
    /// blocks already known in this macroblock.
    pub(super) fn ref_index(
        &mut self,
        l: usize,
        k: usize,
        count: usize,
        known: &[i8; 4],
    ) -> Option<i8> {
        if count < 2 {
            return Some(0);
        }
        if !self.i.pps.cabac {
            let r = &mut self.r[0];
            let v = if count == 2 { 1 - r.get(1) } else { r.ue() };
            return ((v as usize) < count).then_some(v as i8);
        }
        let mut c = self.ref_context(l, k, known);
        let mut v = 0;
        while self.bin(c) != 0 {
            c = 58 + (v > 0) as usize;
            v += 1;
            if v as usize >= count {
                return None;
            }
        }
        Some(v)
    }
    pub(super) fn vector_diff(&mut self, l: usize, at: usize) -> Vector {
        if !self.i.pps.cabac {
            let r = &mut self.r[0];
            return [r.se() as i16, r.se() as i16];
        }
        let (a, b) = (self.c.diffs[l][at - 1], self.c.diffs[l][at - 8]);
        std::array::from_fn(|i| {
            let sum = a[i] as u32 + b[i] as u32;
            self.e.mvd(&mut self.ctx, 40 + 7 * i, sum) as i16
        })
    }
    pub fn pattern(&mut self, intra: bool) -> Option<usize> {
        if !self.i.pps.cabac {
            let v = self.r[0].ue() as usize;
            return if matches!(self.format, 1 | 2) {
                CBP[!intra as usize].get(v)
            } else {
                CBP_LUMA[!intra as usize].get(v)
            }
            .map(|&v| v as usize);
        }
        let mut v = self.luma_pattern();
        if matches!(self.format, 1 | 2) {
            let near = |n: u16, k: usize| {
                let left = self
                    .s
                    .left
                    .is_some_and(|m| self.grid.cbp[m[0]] >> 4 & 3 >= n);
                let top = self.s.top.is_some_and(|m| self.grid.cbp[m] >> 4 & 3 >= n);
                k + left as usize + 2 * top as usize
            };
            let (first, second) = (near(1, 77), near(2, 81));
            if self.bin(first) != 0 {
                v += 16 << self.bin(second)
            }
        }
        Some(v)
    }
    fn luma_pattern(&mut self) -> usize {
        // Unavailable neighbours count as coded luma without chroma.
        let l: [usize; 2] = match self.s.left {
            Some(m) => std::array::from_fn(|y| {
                let (i, row) = self.s.beside(y, 2);
                self.grid.cbp[m[i]] as usize >> (2 * row + 1) & 1
            }),
            None => [1; 2],
        };
        let t = self.s.top.map_or(15, |m| self.grid.cbp[m] as usize) >> 2;
        let mut v = 0usize;
        for i in 0..4 {
            let a = if i % 2 == 0 {
                l[i / 2]
            } else {
                v >> (i - 1) & 1
            };
            let b = if i < 2 { t >> i & 1 } else { v >> (i - 2) & 1 };
            v |= (self.bin(76 - a - 2 * b) as usize) << i
        }
        v
    }
    pub(super) fn quantizer(&mut self) -> Fault {
        let limit = 52 + self.bias[0];
        let delta = if self.i.pps.cabac {
            let mut v = 0;
            let mut c = 60 + self.delta as usize;
            while self.bin(c) != 0 {
                c = 62 + (v > 0) as usize;
                v += 1;
                if v > 2 * limit {
                    return None;
                }
            }
            self.delta = v != 0;
            if v % 2 == 1 { (v + 1) / 2 } else { -v / 2 }
        } else {
            self.r[0].se()
        };
        if delta.abs() > limit {
            return None;
        }
        self.qp = (self.qp + delta).rem_euclid(limit);
        Some(())
    }
    /// Read the quantizer change that follows a coded block pattern.
    pub fn update_quantizer(&mut self, cbp: usize) -> Fault {
        if cbp != 0 {
            return self.quantizer();
        }
        self.delta = false;
        Some(())
    }
}
