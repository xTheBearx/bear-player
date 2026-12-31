//! Read audio and picture buffers from the active network session.
use super::*;
impl Media {
    /// Return whether the controlled RTP session has an audio track.
    pub fn has_rtp_audio(&self) -> bool {
        self.rtp
            .as_ref()
            .is_some_and(|s| matches!(&s.source,Source::Control(c) if c.audio.is_some()))
    }
    /// Request stereo PCM frames from a controlled RTP session. An absent audio
    /// track yields an empty vector. Read or decode failures return a message.
    pub fn rtp_audio(&mut self, frames: usize) -> Result<Vec<[f32; 2]>> {
        if let Some(s) = self.rtp.as_mut()
            && let Source::Control(c) = &mut s.source
            && c.audio.is_some()
        {
            return c.samples(frames);
        }
        Ok(vec![])
    }
    /// Take a buffered picture or read and decode the next RTP picture. Returns
    /// owned frame bytes, `None` when no picture is produced or an error
    /// message for a closed or failed stream.
    pub fn next_rtp_frame(&mut self) -> Result<Option<Vec<u8>>> {
        if let Some(frame) = self.frames.pop() {
            return Ok(Some(frame));
        }
        let mut stream = self.rtp.take().ok_or("RTP closed")?;
        let got = stream.picture(self);
        self.rtp = Some(stream);
        if !got? {
            return Ok(None);
        }
        Ok(self.frames.pop())
    }
}
