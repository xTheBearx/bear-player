//! Read ASF stream headers from memory or a seekable file.

use super::*;

impl Parser {
    // The WMA synthesis window discards two startup blocks. Anchor the
    // first returned PCM sample at its presentation time, including when
    // a single ASF media object carries more than one coded block.
    pub(super) fn audio_start(&self) -> Option<usize> {
        let t = self.first_ms?;
        let tag = short(&self.fmt, 0)?;
        if tag == 0x162 {
            let rate = le(&self.fmt, 4)?;
            return t.checked_add(
                (1000 * wmapro::frame_samples(rate, short(&self.fmt, 32)?)? + rate / 2)
                    .checked_div(rate)?,
            );
        }
        if matches!(tag, 0x160 | 0x161) {
            let rate = le(&self.fmt, 4)?;
            let n = wma::frame_samples(rate, tag == 0x160)?;
            let estimate = t.checked_add((2000 * n + rate / 2) / rate)?;
            // ASF uses integral milliseconds. Preserve muxer rounding when
            // an object starts at this boundary instead of accumulating it.
            Some(
                self.startup
                    .into_iter()
                    .flatten()
                    .min_by_key(|t| t.abs_diff(estimate))
                    .filter(|t| t.abs_diff(estimate) <= 1)
                    .unwrap_or(estimate),
            )
        } else {
            Some(t)
        }
    }

    pub(super) fn new(id: usize, fmt: Vec<u8>, video: bool) -> Self {
        Self {
            last_ms: 0,
            waiting: false,
            complete: (0, 0, 0),
            heads: vec![],
            first_ms: None,
            frame_prefix: None,
            startup: [None; 3],
            pictures: video.then(Vec::new),
            id,
            fmt,
            track: Track::default(),
            remaining: 0,
            size: 0,
        }
    }
}

impl Film {
    pub(super) fn open(get: Get) -> Option<Self> {
        let h = get(0, 30)?;
        if h[..16] != HEADER {
            return None;
        }
        let pos = q(&h, 16)?;
        if !(30..=16 * 1024 * 1024).contains(&pos) {
            return None;
        }
        let header = get(30, pos as usize - 30)?;
        let (size, video, audio) = Self::objects(&header, le(&h, 24)?)?;
        let data = get(pos, 50)?;
        if size == 0 || data[0] != 0x36 || data[1..16] != HEADER[1..] {
            return None;
        }
        let count = q(&data, 40)?;
        if count.checked_mul(size as u64)?.checked_add(50)? != q(&data, 16)? {
            return None;
        }
        Some(Self {
            video,
            audio,
            base: pos + 50,
            size,
            count,
            next: 0,
        })
    }
    fn packet_size(obj: &[u8]) -> Option<usize> {
        let size = le(obj, 92)?;
        (size == le(obj, 96)? && (16..=2 * 1024 * 1024).contains(&size)).then_some(size)
    }
    fn objects(mut b: &[u8], count: usize) -> Option<(usize, Option<Parser>, Option<Parser>)> {
        let mut size = 0;
        let (mut video, mut audio) = (None, None);
        for _ in 0..count {
            let n = usize::try_from(q(b, 16)?).ok()?;
            if n < 24 {
                return None;
            }
            let obj = take(&mut b, n)?;
            if obj[..16] == FILE {
                size = Self::packet_size(obj)?;
            } else if obj[..16] == STREAM && obj.get(24..40)? == VIDEO && video.is_none() {
                video = Self::stream(obj, true)?
            } else if obj[..16] == STREAM && obj.get(24..40)? == AUDIO && audio.is_none() {
                audio = Self::stream(obj, false)?
            }
        }
        Some((size, video, audio))
    }
    /// The parser for a stream if its codec is known.
    fn stream(obj: &[u8], video: bool) -> Option<Option<Parser>> {
        let id = short(obj, 72)?;
        if id & 0x8000 != 0 || id & 127 == 0 {
            return Some(None);
        }
        let fmt = obj.get(78..78 + le(obj, 64)?)?;
        let found = |fmt: &[u8]| Some(Parser::new(id & 127, fmt.to_vec(), video));
        if video {
            let known = matches!(fmt.get(27..31)?, b"WMV1" | b"WMV2" | b"WMV3" | b"WVC1");
            return Some(found(fmt).filter(|_| known && fmt.len() >= 51));
        }
        let correction = obj.get(78 + fmt.len()..78 + fmt.len() + le(obj, 68)?)?;
        if correction.first().is_some_and(|v| *v > 1) {
            return Some(None);
        }
        let Some(format) = wave_format(fmt) else {
            return Some(None);
        };
        let known = matches!(
            short(&format, 0)?,
            1 | 3 | 6 | 7 | 0x50 | 0x55 | 0x2000 | 10 | 0x160..=0x163
        );
        Some(found(&format).filter(|_| known))
    }
    /// Read one packet. False at the end.
    pub(super) fn step(&mut self, get: Get) -> Option<bool> {
        if self.next >= self.count {
            return Some(false);
        }
        index::active()?;
        let pos = self.base + self.next * self.size as u64;
        let packet = get(pos, self.size)?;
        self.next += 1;
        for part in [&mut self.video, &mut self.audio] {
            if let Some(p) = part
                && p.packet(pos, &packet).is_none()
            {
                *part = None
            }
        }
        Some(true)
    }
    /// Pictures and sound of a whole file.
    fn read(get: Get) -> Option<[Option<Parser>; 2]> {
        let mut film = Self::open(get)?;
        while film.step(get)? {}
        let whole = |p: &Parser| p.remaining == 0 && p.track.length > 0;
        Some([film.video, film.audio].map(|p| p.filter(whole)))
    }
    pub(super) fn file(input: &mut Input) -> Option<[Option<Parser>; 2]> {
        input.read_ahead();
        Self::read(&mut |pos, n| Some(input.get(pos, n)?.to_vec()))
    }
    pub(super) fn memory(b: &[u8]) -> Option<[Option<Parser>; 2]> {
        Self::read(&mut |pos, n| {
            let pos = usize::try_from(pos).ok()?;
            Some(b.get(pos..pos.checked_add(n)?)?.to_vec())
        })
    }
}
