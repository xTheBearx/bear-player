//! Align the indexed audio stream with its partial view.

use super::*;

impl Reader {
    /// The byte of this sound at which a part of it begins, and the sample.
    fn place(&self, part: &Self) -> Option<(u64, usize)> {
        let place = part.input.get_ref().place(0)?;
        let byte = self.input.get_ref().find(place)?;
        let sample = match &self.audio {
            Audio::Wma(a) => a.at(byte)?,
            Audio::Pcm(_, stride) => byte as usize / *stride,
            _ if byte == 0 => 0,
            _ => return None,
        };
        Some((byte, sample))
    }
    /// How much later a part of this sound begins than here.
    pub(super) fn offset(&self, part: &Self) -> Option<i64> {
        let (_, sample) = self.place(part)?;
        Some(part.delay as i64 - (self.delay + sample) as i64)
    }
    /// Take over what the decoder for a part knows.
    pub(super) fn resume(&mut self, part: &Self) {
        let place = self.place(part);
        if let (Some((byte, _)), Audio::Wma(a), Audio::Wma(b)) =
            (place, &mut self.audio, &part.audio)
        {
            a.resume(b, byte)
        }
    }
}
