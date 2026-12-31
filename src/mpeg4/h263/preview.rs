//! Read and restore adjacent macroblock state for overlapped prediction.
use super::*;

impl Decoder {
    /// Overlapped prediction wants to know the vectors of the next
    /// macroblock already.
    pub(super) fn look_ahead(&mut self, b: &Bits) {
        if self.at[0] + 1 >= self.count[0] {
            return;
        }
        self.remember();
        let mut b = b.clone();
        let keep = self.mb.clone();
        self.at[0] += 1;
        self.mb = Macroblock::default();
        self.now.kinds[self.at[1] * self.count[0] + self.at[0]] = 0;
        let _ = self.preview(&mut b);
        let i = self.index();
        self.now.kinds[i] = self.mb.kind;
        self.at[0] -= 1;
        self.mb = keep
    }
    fn preview(&mut self, b: &mut Bits) -> Option<()> {
        let bits = loop {
            if b.flag()? {
                self.mb.kind = EMPTY;
                self.fill([0; 2], false);
                return Some(());
            }
            let v = INTER_TYPE.read(b)?;
            if v != 20 {
                break v;
            }
        };
        if bits & 4 != 0 {
            self.mb.kind = INTRA;
            return Some(());
        }
        LUMA.read(b)?;
        if bits & 8 != 0 {
            let n = match (self.modes.modified_quant, b.peek(1)) {
                (false, _) | (true, 1) => 2,
                _ => 6,
            };
            b.skip(n)?
        }
        if bits & 16 != 0 {
            self.h263_four(b)
        } else {
            let v = self.h263_vector(b, 0, false)?;
            self.fill(v, false);
            Some(())
        }
    }
}
