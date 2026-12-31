//! Render clips from the ordinary isolated RGB and stereo sample streams.
use super::*;
use std::io::BufWriter;

pub(super) struct Reader<'a> {
    pub clip: &'a Clip,
    pub media: Playback,
    pub rate: u32,
    pub samples: u32,
    first: usize,
    written: u32,
}

impl<'a> Reader<'a> {
    fn new(clip: &'a Clip, mut media: Playback) -> ResultOf<Self> {
        let rate = if media.source.audio {
            media.source.rate
        } else {
            0
        };
        if media.source.live || media.source.still || !(media.source.audio || media.source.video) {
            return Err(io::Error::other("Expected seekable audio or video"));
        }
        if rate > 768000 || media.source.audio && rate == 0 {
            return Err(io::Error::other("Unsupported audio sample rate"));
        }
        let sample = |t: f64| (t * f64::from(rate)).round() as usize;
        let first = sample(clip.start);
        let count = sample(clip.end).saturating_sub(first);
        if count > (LIMIT as usize - 44) / 4 {
            return Err(io::Error::other(TOO_LARGE));
        }
        media.seek(clip.start);
        Ok(Self {
            clip,
            media,
            rate,
            samples: count as u32,
            first,
            written: 0,
        })
    }

    pub fn wait(&mut self, time: f64) -> ResultOf<()> {
        let started = Instant::now();
        loop {
            self.clip.check()?;
            let cursor = (self.first + self.written as usize) as f64;
            let audio = cursor / f64::from(self.rate.max(1));
            let ready = self.media.poll_retaining(time, audio);
            if ready.map_err(io::Error::other)? {
                return Ok(());
            }
            if started.elapsed() > crate::isolation::STEP {
                return Err(io::Error::other("Clip decoder timed out"));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn audio(&mut self, dest: &mut impl Write, until: u32) -> ResultOf<()> {
        while self.written < until {
            self.clip.check()?;
            let from = self.first + self.written as usize;
            let time = (from as f64 + 0.125) / f64::from(self.rate);
            self.wait(time)?;
            let count = (until - self.written).min(4096);
            let mut buf = [0; 4096 * 4];
            let mut bytes = 0;
            for i in 0..count {
                let Some(pair) = self.media.sample(from + i as usize) else {
                    break;
                };
                for sample in pair {
                    let value = (sample * 32768.).round() as i16;
                    buf[bytes..bytes + 2].copy_from_slice(&value.to_le_bytes());
                    bytes += 2;
                }
                self.written += 1;
            }
            if bytes == 0 {
                return Err(io::Error::other("Audio ends before the B mark"));
            }
            dest.write_all(&buf[..bytes])?;
        }
        Ok(())
    }

    fn wave(&mut self, dest: &mut impl Write) -> ResultOf<()> {
        let mut header = [0; 44];
        header[..4].copy_from_slice(b"RIFF");
        header[8..24].copy_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        header[24..28].copy_from_slice(&self.rate.to_le_bytes());
        header[28..32].copy_from_slice(&(4 * self.rate).to_le_bytes());
        header[32..40].copy_from_slice(b"\x04\0\x10\0data");
        exact::wave_size(&mut header, self.samples * 4);
        dest.write_all(&header)?;
        self.audio(dest, self.samples)
    }
}

pub(super) fn export(clip: &Clip, file: &mut File, media: Playback) -> Format {
    let mut reader = Reader::new(clip, media)?;
    let mut output = BufWriter::with_capacity(128 << 10, file);
    let ext = if reader.media.source.video {
        avi::write(&mut reader, &mut output)?;
        "avi"
    } else {
        reader.wave(&mut output)?;
        "wav"
    };
    output.flush()?;
    Ok(ext)
}
