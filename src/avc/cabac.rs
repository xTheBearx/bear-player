// Bit-serial arithmetic decoder shared with HEVC, ITU-T H.264 section 9.3.
// The context state stores twice the smaller probability index plus the most
// probable symbol.
use super::{Bits, tables::*};
pub struct Reader<'a> {
    bits: Bits<'a>,
    range: u16,
    offset: u16,
    states: [u8; 460],
}
impl<'a> Reader<'a> {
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
    pub(crate) fn hevc(
        mut bits: Bits<'a>,
        qp: i32,
        init: &[u8],
        past: Option<&[u8]>,
    ) -> Option<Self> {
        while bits.pos % 8 != 0 {
            if !bits.flag()? {
                return None;
            }
        }
        let offset = bits.get(9)? as u16;
        if offset >= 510 {
            return None;
        }
        let mut states = [0; 460];
        for (i, &v) in init.iter().enumerate() {
            let m = (v >> 4) as i32 * 5 - 45;
            let n = (v & 15) as i32 * 8 - 16;
            let p = ((m * qp.clamp(0, 51) >> 4) + n).clamp(1, 126) as u8;
            states[i] = if let Some(old) = past {
                *old.get(i)?
            } else if p < 64 {
                2 * p
            } else {
                2 * (127 - p) + 1
            }
        }
        Some(Self {
            bits,
            range: 510,
            offset,
            states,
        })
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
