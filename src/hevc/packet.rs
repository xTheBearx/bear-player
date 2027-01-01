//! Parse HEVC decoder configuration records and length-prefixed samples.

use super::*;

// ISO/IEC 14496-15 HEVCDecoderConfigurationRecord and length-prefixed NAL units.
impl Decoder {
    pub fn config(&mut self, m: &mut Media, b: &[u8]) -> Option<usize> {
        if b.len() < 23 {
            return None;
        }
        let size = (b[21] & 3) as usize + 1;
        let mut bytes = &b[23..];
        for _ in 0..b[22] {
            let count = u16::from_be_bytes(bytes.get(1..3)?.try_into().ok()?);
            bytes = &bytes[3..];
            for _ in 0..count {
                let len = u16::from_be_bytes(bytes.get(..2)?.try_into().ok()?) as usize;
                let unit = bytes.get(2..2 + len)?;
                self.nal(m, unit)?;
                bytes = &bytes[2 + len..];
            }
        }
        Some(size)
    }
    /// Decode one access unit. `size` is the width of length prefixes, or
    /// zero for start codes. At most one picture is added to the frames.
    pub fn packet(&mut self, m: &mut Media, b: &[u8], size: usize) -> Option<()> {
        let before = m.frames.len();
        self.hidden = false;
        let mut result = self.consume(m, b, size);
        result = self.finish(m).and(result);
        if m.recovery && m.frames.len() > before {
            result = Some(())
        }
        // Two fields or a repeated picture in one packet: keep the first.
        m.frames.truncate(before + 1);
        result.filter(|_| {
            let collected = matches!(self.mode, Mode::Collect(Some(_)));
            m.frames.len() == before + 1 || self.hidden || collected
        })
    }
    fn consume(&mut self, m: &mut Media, mut b: &[u8], size: usize) -> Option<()> {
        let mut result = Some(());
        if size == 0 {
            for unit in units(b) {
                result = result.and(self.nal(m, unit))
            }
        } else {
            while b.len() > size {
                let len = b[..size].iter().fold(0usize, |a, &v| 256 * a + v as usize);
                let Some(unit) = b.get(size..size + len) else {
                    self.refuse();
                    // Decode what there is of a truncated unit.
                    if m.recovery {
                        self.nal(m, &b[size..]);
                    }
                    self.damaged = true;
                    result = result.filter(|_| m.recovery);
                    break;
                };
                result = result.and(self.nal(m, unit));
                b = &b[size + len..];
            }
        }
        result
    }
}
