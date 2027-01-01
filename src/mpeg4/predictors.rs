//! Per-block quantizers, neighbour access and predictor state.
use super::*;

impl Decoder {
    pub(super) fn index(&self) -> usize {
        self.at[1] * self.count[0] + self.at[0]
    }
    /// Position of a luma block among the vectors and predictors.
    pub(super) fn corner(&self, n: usize) -> usize {
        self.memory[0].at(2 * self.at[0] + (n & 1), 2 * self.at[1] + (n >> 1))
    }
    /// Plane and position of any block among the predictors.
    pub(super) fn place(&self, n: usize) -> (usize, usize) {
        if n < 4 {
            (0, self.corner(n))
        } else {
            (n - 3, self.memory[1].at(self.at[0], self.at[1]))
        }
    }
    pub(super) fn set_quant(&mut self, q: i32) {
        self.quant = q.clamp(1, 31)
    }
    pub(super) fn chroma_quant(&self) -> i32 {
        if self.modes.modified_quant {
            CHROMA_QUANT[self.quant as usize] as i32
        } else {
            self.quant
        }
    }
    /// The vector to expect for a block from those around it.
    pub(super) fn expect(&mut self, n: usize, back: bool) -> Vector {
        let i = self.corner(n);
        let stride = self.memory[0].stride;
        let v = if back {
            &mut self.behind
        } else {
            &mut self.now.vectors
        };
        let read = |v: &[[i16; 2]], i: usize| v[i].map(i32::from);
        let mut a = read(v, i - 1);
        let c = i - stride + [2, 1, 1, 0][n] - usize::from(n == 3);
        if self.first && n < 3 {
            let begins = self.at[0] == self.start[0];
            if n == 2 {
                if begins {
                    v[i - 1] = [0; 2];
                    a = [0; 2];
                }
                return Self::middle_vector(a, read(v, i - stride), read(v, c));
            }
            if n == 0 && begins {
                return [0; 2];
            }
            if self.at[0] + 1 == self.start[0] && matches!(self.flavour, Flavour::Mpeg4(_)) {
                return Self::before_start(n, self.at[0], a, read(v, c));
            }
            return a;
        }
        Self::middle_vector(a, read(v, i - stride), read(v, c))
    }

    fn middle_vector(a: Vector, b: Vector, c: Vector) -> Vector {
        [0, 1].map(|k| median(a[k], b[k], c[k]))
    }
    fn before_start(n: usize, x: usize, a: Vector, c: Vector) -> Vector {
        if n == 0 && x == 0 {
            c
        } else {
            Self::middle_vector(a, [0; 2], c)
        }
    }
    /// One component of a vector as a difference.
    pub(super) fn component(&mut self, b: &mut Bits, near: i32, code: usize) -> Option<i32> {
        let v = VECTOR.read(b)? as i32;
        if v == 0 {
            return Some(near);
        }
        let minus = b.flag()?;
        let shift = code - 1;
        let mut v = v;
        if shift > 0 {
            v = ((v - 1) << shift | b.get(shift)? as i32) + 1
        }
        let v = near + if minus { -v } else { v };
        if self.modes.long {
            return Some(if near < -31 && v < -63 {
                v + 64
            } else if near > 32 && v > 63 {
                v - 64
            } else {
                v
            });
        }
        let n = 27 - code as u32;
        Some(v << n >> n)
    }
    /// Keep the vectors for prediction and for B pictures.
    pub(super) fn remember(&mut self) {
        let i = self.index();
        self.now.kinds[i] = self.mb.kind;
        self.quants[i] = self.quant as u8;
        if self.head.kind == Kind::B {
            return;
        }
        let v = self.mb.vectors[0];
        let mv = match self.mb.shape {
            Shape::Four => return,
            _ if self.mb.intra => [0; 2],
            Shape::Whole => v[0],
            Shape::Fields => {
                let small = [v[0], v[1]].map(|v| v.map(|v| v as i16));
                self.now.fields[i] = (small, self.mb.select[0]);
                let x = v[0][0] + v[1][0];
                [x >> 1 | x & 1, v[0][1] + v[1][1]]
            }
        };
        self.fill(mv, false)
    }
    pub(super) fn fill(&mut self, mv: Vector, back: bool) {
        let mv = mv.map(|v| v as i16);
        let i = self.corner(0);
        let stride = self.memory[0].stride;
        let v = if back {
            &mut self.behind
        } else {
            &mut self.now.vectors
        };
        v[i..i + 2].fill(mv);
        v[i + stride..i + stride + 2].fill(mv)
    }
    /// No later block takes predictions from this macroblock.
    pub(super) fn clean(&mut self) {
        for n in 0..6 {
            let (k, i) = self.place(n);
            self.memory[k].clear(i)
        }
    }
}
