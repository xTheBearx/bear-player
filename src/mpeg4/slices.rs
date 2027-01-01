//! Slice decoding, resynchronisation and padding detection.
use super::*;

impl Decoder {
    pub(super) fn slices(&mut self, b: &mut Bits) {
        let mut origin = b.pos;
        let _ = self.slice(b);
        while self.at[1] < self.count[1] {
            if self.resynchronise(b, &mut origin).is_none() {
                break;
            }
            if let Flavour::Mpeg4(_) = self.flavour {
                self.forget()
            }
            let _ = self.slice(b);
        }
    }
    /// Find the header of the next part of the picture, right here or in the
    /// data since the last one.
    fn resynchronise(&mut self, b: &mut Bits, origin: &mut usize) -> Option<()> {
        if let Flavour::Mpeg4(_) = self.flavour {
            b.pos = (b.pos + 1).next_multiple_of(8)
        }
        let mut try_here = |b: &mut Bits| {
            let start = b.clone();
            let ok = b.peek(16) == 0 && self.part(b).is_some();
            if !ok {
                *b = start
            }
            ok
        };
        if !try_here(b) {
            b.pos = origin.next_multiple_of(8);
            loop {
                if b.pos + 27 > b.data.len() * 8 {
                    return None;
                }
                if try_here(b) {
                    break;
                }
                b.pos += 8
            }
        }
        *origin = b.pos;
        Some(())
    }
    fn part(&mut self, b: &mut Bits) -> Option<()> {
        if let Flavour::Mpeg4(_) = self.flavour {
            let [mw, mh] = self.count;
            let (at, quant) = self.stream.part(b, &mut self.head, mw * mh)?;
            self.at = [at % mw, at / mw];
            if quant > 0 {
                self.quant = quant as i32
            }
            return Some(());
        }
        self.group(b)
    }
    /// What came before does not serve for prediction any more.
    pub(super) fn forget(&mut self) {
        let [x, y] = self.at;
        for (k, m) in self.memory.iter_mut().enumerate() {
            let n = if k == 0 { 2 } else { 1 };
            let from = m.at(n * x, n * y) - m.stride - 1;
            let to = (from + n * m.stride + 1).min(m.ac.len());
            m.ac[from..to].fill([0; 16])
        }
        self.predicted = Default::default()
    }
    /// Macroblocks up to the end of this part of the picture.
    fn slice(&mut self, b: &mut Bits) -> Option<()> {
        self.start = self.at;
        self.first = true;
        self.set_quant(self.quant);

        let split = self.read_partitions(b)?;
        let [mw, mh] = self.count;
        while self.at[1] < mh {
            while self.at[0] < mw {
                if self.slice_block(b, split)? {
                    self.finish_slice(mw);
                    return Some(());
                }
            }
            self.at = [0, self.at[1] + 1]
        }
        self.judge_padding(b);
        Some(())
    }

    fn finish_slice(&mut self, mw: usize) {
        self.stream.padding_score -= 1;
        if self.at[0] == mw {
            self.at = [0, self.at[1] + 1]
        }
    }
    fn read_partitions(&mut self, b: &mut Bits) -> Option<bool> {
        let split = matches!(self.flavour, Flavour::Mpeg4(_))
            && self.stream.tools.partitioned
            && self.head.kind != Kind::B;
        if split {
            let quant = self.quant;
            self.partitions(b)?;
            self.at = self.start;
            self.first = true;
            self.set_quant(quant)
        }

        Some(split)
    }
    fn slice_block(&mut self, b: &mut Bits, split: bool) -> Option<bool> {
        if self.at == [self.start[0], self.start[1] + 1] {
            self.first = false
        }
        self.mb = Macroblock {
            interlaced: self.mb.interlaced,
            from_left: self.mb.from_left,
            ..Macroblock::default()
        };
        let end = if split {
            self.split(b)
        } else if let Flavour::Mpeg4(_) = self.flavour {
            self.macroblock(b)
        } else {
            self.h263_macroblock(b)
        };
        let Some(end) = end else {
            self.blocks.fill([0; 64]);
            return None;
        };
        self.remember();
        self.reconstruct();
        if self.modes.filter {
            self.smooth()
        }
        self.at[0] += 1;

        Some(end)
    }
    /// The picture ended without the end of its data. Learn whether the
    /// encoder leaves out the bits that mark it.
    fn judge_padding(&mut self, b: &Bits) {
        let left = (b.data.len() * 8) as i64 - b.pos as i64;
        let score = &mut self.stream.padding_score;
        let split = self.stream.tools.partitioned;
        if let Flavour::Mpeg4(_) = self.flavour {
            if split {
                self.stream.bugs.padding = false;
                return;
            }

            *score += Self::padding_evidence(b, left);
            self.stream.bugs.padding = *score > -2
        }
    }

    fn padding_evidence(b: &Bits, left: i64) -> i64 {
        let mut delta = 0;
        if left >= 48 && b.peek(24) == 0x4010 {
            delta += 32
        }
        if (0..137).contains(&left) {
            if left == 0 {
                delta += 16
            } else if left != 1 {
                delta += Self::partial_padding(b, left);
            }
        }
        delta
    }
    fn partial_padding(b: &Bits, left: i64) -> i64 {
        let full = b.peek(8) | 0x7f >> (7 - (b.pos & 7)) == 0x7f;
        if full && left <= 8 {
            -1
        } else if full && (b.pos + 8) & 8 != 0 && left <= 16 {
            4
        } else {
            1
        }
    }
}
