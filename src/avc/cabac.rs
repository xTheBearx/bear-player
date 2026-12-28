// ITU-T H.264 §9.3. The context state stores twice the smaller
// initialization probability index plus the most probable symbol.
use super::{Bits, Plane, residual::SCAN, tables::*};
#[derive(Default, Copy, Clone)]
pub struct Mb {
    pub skipped: bool,
    pub direct: bool,
    pub i16: bool,
    pub big: bool,
    pub cbp: usize,
    pub chroma: usize,
    pub dc: [bool; 3],
}
pub struct Reader<'a> {
    pub field: bool,
    bits: Bits<'a>,
    range: u16,
    offset: u16,
    states: [u8; 460],
    pub history: Vec<Mb>,
    pub left: Option<Mb>,
    pub top: Option<Mb>,
    pub last_delta: bool,
}
impl<'a> Reader<'a> {
    pub fn new(mut bits: Bits<'a>, qp: i32, model: usize) -> Option<Self> {
        while bits.pos % 8 != 0 {
            if !bits.flag()? {
                return None;
            }
        }
        let offset = bits.get(9)? as u16;
        if offset >= 510 {
            return None;
        }
        let table = INIT.get(model)?;
        let states = std::array::from_fn(|i| {
            let p = ((table[i * 2] as i32 * qp >> 4) + table[i * 2 + 1] as i32).clamp(1, 126) as u8;
            if p < 64 { 2 * p } else { (127 - p) * 2 + 1 }
        });
        Some(Self {
            field: false,
            bits,
            states,
            range: 510,
            offset,
            history: vec![],
            left: None,
            top: None,
            last_delta: false,
        })
    }
    fn renorm(&mut self) -> Option<()> {
        while self.range < 256 {
            self.range *= 2;
            self.offset = self.offset * 2 + self.bits.get(1)? as u16
        }
        Some(())
    }
    pub fn bin(&mut self, c: usize) -> Option<usize> {
        let state = *self.states.get(c)? as usize;
        let sub = RANGE[state / 2][(self.range as usize >> 6) & 3];
        self.range -= sub;
        let mut v = state & 1;
        if self.offset >= self.range {
            self.offset -= self.range;
            self.range = sub;
            v ^= 1
        }
        self.states[c] = TRANS[state][v];
        self.renorm()?;
        Some(v)
    }
    pub(crate) fn bypass(&mut self) -> Option<usize> {
        self.offset = self.offset * 2 + self.bits.get(1)? as u16;
        if self.offset >= self.range {
            self.offset -= self.range;
            Some(1)
        } else {
            Some(0)
        }
    }
    pub fn terminate(&mut self) -> Option<bool> {
        self.range -= 2;
        if self.offset >= self.range {
            return Some(true);
        }
        self.renorm()?;
        Some(false)
    }
    pub fn begin(&mut self, index: usize, cols: usize, mbaff: bool, first: usize) -> Option<()> {
        if mbaff {
            self.left = if index / 2 % cols == 0 {
                None
            } else {
                self.history.get(index - 2).copied()
            };
            self.top = if index % 2 != 0 {
                self.history.last().copied()
            } else {
                index
                    .checked_sub(cols * 2 - 1)
                    .and_then(|k| self.history.get(k).copied())
            };
            return Some(());
        }
        self.left = if index == 0 || (index + first) % cols == 0 {
            None
        } else {
            self.history.last().copied()
        };
        self.top = index.checked_sub(cols).map(|k| self.history[k]);
        Some(())
    }
    fn neighbors(&self, f: impl Fn(Mb) -> bool) -> usize {
        [self.left, self.top]
            .into_iter()
            .flatten()
            .filter(|&m| f(m))
            .count()
    }
    pub fn skip(&mut self, b: bool) -> Option<bool> {
        Some(self.bin(if b { 24 } else { 11 } + self.neighbors(|m| !m.skipped))? != 0)
    }
    fn intra(&mut self, start: usize) -> Option<usize> {
        let pure = start == 3;
        if self.bin(start + if pure { self.neighbors(|m| m.i16) } else { 0 })? == 0 {
            return Some(0);
        }
        if self.terminate()? {
            return None;
        }
        let k = start + if pure { 3 } else { 1 };
        let mut v = 1 + 12 * self.bin(k)?;
        if self.bin(k + 1)? != 0 {
            v += 4 + 4 * self.bin(k + 1 + pure as usize)?
        }
        let a = k + 2 + pure as usize;
        Some(v + 2 * self.bin(a)? + self.bin(a + pure as usize)?)
    }
    pub fn kind(&mut self, p: bool, b: bool) -> Option<usize> {
        if b {
            if self.bin(27 + self.neighbors(|m| !m.direct))? == 0 {
                return Some(0);
            }
            if self.bin(30)? == 0 {
                return Some(1 + self.bin(32)?);
            }
            let mut v = self.bin(31)?;
            for _ in 0..3 {
                v = 2 * v + self.bin(32)?
            }
            return Some(match v {
                0..=7 => 3 + v,
                13 => 23 + self.intra(32)?,
                14 => 11,
                15 => 22,
                _ => 2 * v + self.bin(32)? - 4,
            });
        }
        if !p {
            return self.intra(3);
        }
        if self.bin(14)? != 0 {
            return Some(5 + self.intra(17)?);
        }
        if self.bin(15)? == 0 {
            Some(self.bin(16)? * 3)
        } else {
            Some(2 - self.bin(17)?)
        }
    }
    pub fn sub(&mut self) -> Option<usize> {
        if self.bin(21)? != 0 {
            Some(0)
        } else if self.bin(22)? == 0 {
            Some(1)
        } else {
            Some(3 - self.bin(23)?)
        }
    }
    pub fn mode(&mut self, pred: usize) -> Option<usize> {
        if self.bin(68)? != 0 {
            return Some(pred);
        }
        let m = self.bin(69)? + 2 * self.bin(69)? + 4 * self.bin(69)?;
        Some(m + usize::from(m >= pred))
    }
    pub fn chroma(&mut self) -> Option<usize> {
        if self.bin(64 + self.neighbors(|m| m.chroma != 0))? == 0 {
            return Some(0);
        }
        if self.bin(67)? == 0 {
            Some(1)
        } else {
            Some(2 + self.bin(67)?)
        }
    }
    pub fn big(&mut self) -> Option<bool> {
        Some(self.bin(399 + self.neighbors(|m| m.big))? != 0)
    }
    pub fn cbp(&mut self) -> Option<usize> {
        let l = self.left.map_or(15, |m| m.cbp);
        let t = self.top.map_or(15, |m| m.cbp);
        let mut v = 0usize;
        for i in 0..4 {
            let x = if i % 2 == 0 {
                l >> (i + 1)
            } else {
                v >> (i - 1)
            };
            let y = if i < 2 { t >> (i + 2) } else { v >> (i - 2) };
            v |= self.bin(76 - (x & 1) - 2 * (y & 1))? << i
        }
        if self.bin(77 + usize::from(l >= 16) + 2 * usize::from(t >= 16))? != 0 {
            v += 16 + 16 * self.bin(81 + usize::from(l >= 32) + 2 * usize::from(t >= 32))?
        }
        Some(v)
    }
    pub fn delta(&mut self) -> Option<i32> {
        let mut v = 0;
        if self.bin(60 + self.last_delta as usize)? != 0 {
            v = 1;
            while self.bin(if v == 1 { 62 } else { 63 })? != 0 {
                v += 1;
                if v > 76 {
                    return None;
                }
            }
        }
        self.last_delta = v != 0;
        Some(if v % 2 == 1 { (v + 1) / 2 } else { -v / 2 })
    }
    pub fn ref_id(&mut self, ctx: usize) -> Option<usize> {
        let mut id = 0;
        while self.bin(
            54 + if id == 0 {
                ctx
            } else if id == 1 {
                4
            } else {
                5
            },
        )? != 0
        {
            id += 1;
            if id > 15 {
                return None;
            }
        }
        Some(id)
    }
    fn escape(&mut self, mut k: usize) -> Option<usize> {
        let mut v = 0;
        while self.bypass()? != 0 {
            v += 1 << k;
            k += 1;
            if k > 16 {
                return None;
            }
        }
        for i in (0..k).rev() {
            v += self.bypass()? << i
        }
        Some(v)
    }
    pub fn mvd(&mut self, axis: usize, sum: i32) -> Option<i32> {
        let base = 40 + axis * 7;
        let ctx = if sum < 3 {
            0
        } else if sum <= 32 {
            1
        } else {
            2
        };
        if self.bin(base + ctx)? == 0 {
            return Some(0);
        }
        let mut n = 1;
        while n < 9 && self.bin(base + (2 + n).min(6))? != 0 {
            n += 1
        }
        if n == 9 {
            n += self.escape(3)?
        }
        Some(if self.bypass()? != 0 {
            -(n as i32)
        } else {
            n as i32
        })
    }
    pub fn coeff(&mut self, cat: usize, ctx: usize) -> Option<Vec<(usize, i32)>> {
        if cat < 5 && self.bin(85 + 4 * cat + ctx)? == 0 {
            return Some(vec![]);
        }
        let max = [16, 15, 16, 4, 15, 64][cat];
        let mut positions = vec![];
        for i in 0..max {
            if i + 1 == max {
                positions.push(i);
                break;
            }
            let a = if self.field {
                [277, 292, 306, 321, 324, 436][cat] + if cat == 5 { FIELD_SIG[i] } else { i }
            } else {
                [105, 120, 134, 149, 152, 402][cat] + if cat == 5 { SIG[i] } else { i }
            };
            if self.bin(a)? == 1 {
                positions.push(i);
                if self.bin(
                    (if self.field {
                        [338, 353, 367, 382, 385, 451]
                    } else {
                        [166, 181, 195, 210, 213, 417]
                    })[cat]
                        + if cat == 5 { LAST[i] } else { i },
                )? == 1
                {
                    break;
                }
            }
        }
        let base = [227, 237, 247, 257, 266, 426][cat];
        let (mut one, mut larger) = (0usize, 0usize);
        let mut out = vec![];
        for i in positions.into_iter().rev() {
            let mut n = 1;
            if self.bin(base + if larger > 0 { 0 } else { (1 + one).min(4) })? == 1 {
                n = 2;
                while n < 15 && self.bin(base + 5 + larger.min(if cat == 3 { 3 } else { 4 }))? == 1
                {
                    n += 1
                }
                if n == 15 {
                    n += self.escape(0)?
                }
                larger += 1
            } else {
                one += 1
            }
            if n > 32767 {
                return None;
            }
            out.push((
                i,
                if self.bypass()? != 0 {
                    -(n as i32)
                } else {
                    n as i32
                },
            ))
        }
        Some(out)
    }
    pub fn block(
        &mut self,
        cat: usize,
        pl: &Plane,
        x: usize,
        y: usize,
        intra: bool,
        component: usize,
    ) -> Option<([i32; 16], usize)> {
        let pos = pl.index(x, y);
        let (l, t) = if cat == 0 || cat == 3 {
            (
                self.left.map_or(intra, |m| m.dc[component]),
                self.top.map_or(intra, |m| m.dc[component]),
            )
        } else {
            (
                if !pl.left(x, y) {
                    intra
                } else {
                    pl.counts[pos - 1] > 0
                },
                if !pl.above(x, y) {
                    intra
                } else {
                    pl.counts[pos - pl.w / 4] > 0
                },
            )
        };
        let mut data = [0; 16];
        let v = self.coeff(cat, l as usize + 2 * t as usize)?;
        for &(i, val) in &v {
            data[if cat == 3 {
                i
            } else {
                (if self.field {
                    super::residual::FIELD_SCAN
                } else {
                    SCAN
                })[i + usize::from(cat == 1 || cat == 4)]
            }] = val
        }
        Some((data, v.len()))
    }
}

// H.265 uses the same arithmetic coding engine and different initialization.
impl<'a> Reader<'a> {
    pub(crate) fn hevc(bits: Bits<'a>, qp: i32, init: &[u8], past: Option<&[u8]>) -> Option<Self> {
        let mut reader = Self::new(bits, qp, 0)?;
        for (i, &v) in init.iter().enumerate() {
            let m = (v >> 4) as i32 * 5 - 45;
            let n = (v & 15) as i32 * 8 - 16;
            let p = ((m * qp.clamp(0, 51) >> 4) + n).clamp(1, 126) as u8;
            reader.states[i] = if let Some(old) = past {
                *old.get(i)?
            } else if p < 64 {
                2 * p
            } else {
                2 * (127 - p) + 1
            }
        }
        Some(reader)
    }
    pub(crate) fn contexts(&self) -> &[u8] {
        &self.states
    }
    pub(crate) fn raw(&mut self, n: usize) -> Option<usize> {
        let mut v = 0;
        for _ in 0..n {
            v = v * 2 + self.bypass()?
        }
        Some(v)
    }
}
