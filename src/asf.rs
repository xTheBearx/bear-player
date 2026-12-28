// Microsoft ASF 01.20.05 sections 3, 5.2 and 9.
// Map selected payloads to the existing seekable elementary stream.
use super::{
    pieces::{Elementary, Track},
    *,
};
use std::{
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
};
const HEADER: [u8; 16] = [
    0x30, 0x26, 0xb2, 0x75, 0x8e, 0x66, 0xcf, 0x11, 0xa6, 0xd9, 0, 0xaa, 0, 0x62, 0xce, 0x6c,
];
const FILE: [u8; 16] = [
    0xa1, 0xdc, 0xab, 0x8c, 0x47, 0xa9, 0xcf, 0x11, 0x8e, 0xe4, 0, 0xc0, 0x0c, 0x20, 0x53, 0x65,
];
const STREAM: [u8; 16] = [
    0x91, 7, 0xdc, 0xb7, 0xb7, 0xa9, 0xcf, 0x11, 0x8e, 0xe6, 0, 0xc0, 0x0c, 0x20, 0x53, 0x65,
];
const VIDEO: [u8; 16] = [
    0xc0, 0xef, 0x19, 0xbc, 0x4d, 0x5b, 0xcf, 0x11, 0xa8, 0xfd, 0, 0x80, 0x5f, 0x5c, 0x44, 0x2b,
];
const AUDIO: [u8; 16] = [
    0x40, 0x9e, 0x69, 0xf8, 0x4d, 0x5b, 0xcf, 0x11, 0xa8, 0xfd, 0, 0x80, 0x5f, 0x5c, 0x44, 0x2b,
];
fn q(b: &[u8], p: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(p..p + 8)?.try_into().ok()?))
}
fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (a, rest) = b.split_at_checked(n)?;
    *b = rest;
    Some(a)
}
fn number(b: &mut &[u8], ty: u8) -> Option<usize> {
    let n = [0, 1, 2, 4][(ty & 3) as usize];
    let mut v = [0; 4];
    v[..n].copy_from_slice(take(b, n)?);
    Some(u32::from_le_bytes(v) as usize)
}
struct Parser {
    first_ms: Option<usize>,
    frame_prefix: Option<u32>,
    startup: [Option<usize>; 3],
    pictures: Option<Vec<(u64, usize, u64, bool, bool)>>,
    id: usize,
    track: Track,
    fmt: Vec<u8>,
    remaining: usize,
    size: usize,
}
impl Parser {
    // The WMA synthesis window discards two startup blocks. Anchor the
    // first returned PCM sample at its presentation time, including when
    // a single ASF media object carries more than one coded block.
    fn audio_start(&self) -> Option<usize> {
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

    fn add(&mut self, offset: u64, len: usize) -> Option<()> {
        if len == 0 || self.track.entries.len() >= 4_000_000 {
            return None;
        }
        self.track.entries.push((self.track.length, offset, 0));
        self.track.length += len as u64;
        Some(())
    }
    fn picture(&mut self, stream: usize, time: usize, payload: &[u8], size: usize) -> Option<()> {
        self.first_ms.get_or_insert(time);
        if self.startup[2].is_none()
            && self.pictures.is_none()
            && let Some(slot) = self.startup.iter_mut().find(|slot| slot.is_none())
        {
            *slot = Some(time);
        }
        if let Some(v) = &mut self.pictures {
            self.frame_prefix =
                (self.fmt.get(27..31) == Some(b"WVC1") && payload.len() < size).then_some(u32::MAX);
            let mut predicted = false;
            let mut bidir = false;
            let vc_repeat = if matches!(self.fmt.get(27..31)?, b"WMV3" | b"WVC1") {
                let (w, h) = (le(&self.fmt, 0)?, le(&self.fmt, 4)?);
                let extra = self.fmt.get(51..)?;
                let seq = if self.fmt[30] == b'3' {
                    wmv::vc1::Sequence::wmv3(extra)
                } else {
                    wmv::vc1::Sequence::wvc1(extra, w, h)
                };
                bidir = seq.is_some_and(|s| s.b_picture(payload));
                predicted = seq.is_some_and(|s| s.predicted_header(payload));
                size == payload.len()
                    && !seq.is_some_and(|s| s.needs_pair())
                    && seq.and_then(|s| s.repeats(payload, w, h)).is_some()
            } else {
                false
            };
            let key = stream & 128 != 0 && !vc_repeat && !predicted;
            if !key && v.is_empty() {
                return None;
            }
            let second = self.fmt[30] == b'2';
            let repeat = vc_repeat
                || !key
                    && matches!(self.fmt.get(27..31)?, b"WMV1" | b"WMV2")
                    && size == payload.len()
                    && (!second || self.fmt.get(53..55)? == [0xb4, 0x80])
                    && wmv::repeats(payload, second, le(&self.fmt, 0)?, le(&self.fmt, 4)?)
                        .is_some();
            let (start, end) = if repeat {
                let &(a, _, b, _, _) = v.last()?;
                (a, b)
            } else {
                (
                    self.track.length,
                    self.track.length.checked_add(size as u64)?,
                )
            };
            v.push((start, time, end, key && !bidir, bidir));
        }
        Some(())
    }
    fn packet(&mut self, base: u64, packet: &[u8]) -> Option<()> {
        let mut b = packet;
        if b[0] & 128 != 0 {
            let flags = number(&mut b, 1)?;
            if flags & 0x70 != 0 {
                return None;
            }
            take(&mut b, flags & 15)?;
        }
        let flags = number(&mut b, 1)? as u8;
        let props = number(&mut b, 1)? as u8;
        if props >> 6 != 1 {
            return None;
        }
        let len = number(&mut b, flags >> 5)?;
        number(&mut b, flags >> 1)?;
        let padding = number(&mut b, flags >> 3)?;
        take(&mut b, 6)?;
        let end = if len == 0 { packet.len() } else { len };
        if end > packet.len() {
            return None;
        }
        let end = end.checked_sub(padding)?;
        b = packet.get(packet.len() - b.len()..end)?;
        let info = if flags & 1 != 0 {
            number(&mut b, 1)? as u8
        } else {
            1
        };
        for _ in 0..info & 63 {
            let stream = number(&mut b, 1)?;
            number(&mut b, props >> 4)?;
            let offset = number(&mut b, props >> 2)?;
            let n = number(&mut b, props)?;
            let rep = take(&mut b, n)?;
            let len = if flags & 1 != 0 {
                number(&mut b, info >> 6)?
            } else {
                b.len()
            };
            let pos = base + (end - b.len()) as u64;
            let mut payload = take(&mut b, len)?;
            if stream & 127 != self.id {
                continue;
            }
            if n == 1 {
                if self.remaining != 0 {
                    return None;
                }
                let mut time = offset;
                while !payload.is_empty() {
                    let count = number(&mut payload, 1)?;
                    let start = pos + (len - payload.len()) as u64;
                    let part = take(&mut payload, count)?;
                    self.picture(stream, time, part, count)?;
                    time = time.checked_add(rep[0] as usize)?;
                    self.add(start, count)?;
                }
            } else {
                if n >= 8 {
                    let size = le(rep, 0)?;
                    if self.remaining == 0 {
                        self.picture(stream, le(rep, 4)?, payload, size)?;
                        self.size = size;
                        self.remaining = size
                    }
                    if self.size != size {
                        return None;
                    }
                } else if n != 0 {
                    return None;
                }
                if offset != self.size - self.remaining {
                    return None;
                }
                // A frame start code and PTYPE can straddle ASF packets.
                // Keep a four-byte window only until the type is available.
                if let Some(mut prefix) = self.frame_prefix {
                    for &byte in payload.iter() {
                        if prefix == 0x10d {
                            let frame = self.pictures.as_mut()?.last_mut()?;
                            let seq = wmv::vc1::Sequence::wvc1(
                                self.fmt.get(51..)?,
                                le(&self.fmt, 0)?,
                                le(&self.fmt, 4)?,
                            )?;
                            if let Some(kind) = seq.picture_type(byte) {
                                frame.4 = matches!(kind, 8..=11 | 14);
                                frame.3 &= matches!(kind, 12 | 13);
                            }
                            self.frame_prefix = None;
                            break;
                        }
                        prefix = prefix << 8 | u32::from(byte);
                    }
                    if self.frame_prefix.is_some() {
                        self.frame_prefix = Some(prefix);
                    }
                }
                self.remaining = self.remaining.checked_sub(len)?;
                self.add(pos, len)?;
            }
        }
        b.is_empty().then_some(())
    }
    fn parse(mut r: impl Read, video: bool) -> Option<Self> {
        let mut h = [0; 30];
        r.read_exact(&mut h).ok()?;
        if h[..16] != HEADER {
            return None;
        }
        let mut pos = q(&h, 16)?;
        if !(30..=16 * 1024 * 1024).contains(&pos) {
            return None;
        }
        let mut header = vec![0; pos as usize - 30];
        r.read_exact(&mut header).ok()?;
        let mut b = &header[..];
        let mut size = 0;
        let mut sel = None;
        for _ in 0..le(&h, 24)? {
            let n = usize::try_from(q(b, 16)?).ok()?;
            if n < 24 {
                return None;
            }
            let obj = take(&mut b, n)?;
            if obj[..16] == FILE {
                size = le(obj, 92)?;
                if size != le(obj, 96)? || !(16..=2 * 1024 * 1024).contains(&size) {
                    return None;
                }
            } else if obj[..16] == STREAM
                && obj.get(24..40)? == (if video { VIDEO } else { AUDIO })
                && sel.is_none()
            {
                let id = short(obj, 72)?;
                if id & 0x8000 != 0 || id & 127 == 0 {
                    continue;
                }
                let fmt = obj.get(78..78 + le(obj, 64)?)?;
                if video {
                    if matches!(fmt.get(27..31)?, b"WMV1" | b"WMV2" | b"WMV3" | b"WVC1")
                        && fmt.len() >= 51
                    {
                        sel = Some((id & 127, fmt.to_vec()))
                    }
                    continue;
                }
                let correction = obj.get(78 + fmt.len()..78 + fmt.len() + le(obj, 68)?)?;
                if correction.first().is_some_and(|v| *v > 1) {
                    continue;
                }
                let Some(format) = wave_format(fmt) else {
                    continue;
                };
                let fmt = format.as_ref();
                if matches!(
                    short(fmt, 0)?,
                    1 | 3 | 6 | 7 | 0x50 | 0x55 | 0x2000 | 10 | 0x160..=0x163
                ) {
                    sel = Some((id & 127, fmt.to_vec()))
                }
            }
        }
        let (id, fmt) = sel?;
        let mut p = Self {
            first_ms: None,
            frame_prefix: None,
            startup: [None; 3],
            pictures: video.then(Vec::new),
            id,
            fmt,
            track: Track::default(),
            remaining: 0,
            size: 0,
        };
        let mut data = [0; 50];
        r.read_exact(&mut data).ok()?;
        if size == 0 || data[0] != 0x36 || data[1..16] != HEADER[1..] {
            return None;
        }
        let count = q(&data, 40)?;
        if count.checked_mul(size as u64)?.checked_add(50)? != q(&data, 16)? {
            return None;
        }
        pos += 50;
        let mut packet = vec![0; size];
        for _ in 0..count {
            index::active()?;
            r.read_exact(&mut packet).ok()?;
            p.packet(pos, &packet)?;
            pos += size as u64;
        }
        (p.remaining == 0 && p.track.length > 0).then_some(p)
    }
}
enum Audio {
    Coded(Box<stream::Compressed>),
    Pcm(Vec<u8>, usize),
    Wma(wma::Track),
    Pro(wmapro::Track),
    Voice(Box<wmavoice::Track>),
}
pub(crate) struct Reader {
    input: BufReader<Elementary>,
    audio: Audio,
    first_ms: usize,
    rate: u32,
    delay: usize,
}
impl Reader {
    pub(crate) fn open(path: &Path, r: impl Read) -> Option<(Self, u64)> {
        let p = Parser::parse(r, false)?;
        let first_ms = p.audio_start()?;
        let rate = le(&p.fmt, 4)? as u32;
        if rate == 0 {
            return None;
        }
        let end = p.track.length;
        let mut input = BufReader::new(Elementary::open(path, p.track)?);
        let (audio, count) = match short(&p.fmt, 0)? {
            10 => {
                let t = wmavoice::Track::new(&p.fmt, end, &mut input, 0)?;
                let n = t.count();
                (Audio::Voice(Box::new(t)), n as u64)
            }
            0x162 | 0x163 => {
                let t = wmapro::Track::new(&p.fmt, end, &mut input, 0)?;
                let n = t.count();
                (Audio::Pro(t), n as u64)
            }
            0x160 | 0x161 => {
                let t = wma::Track::new(&p.fmt, end, &mut input, 0)?;
                let count = t.count();
                (Audio::Wma(t), count as u64)
            }
            1 | 3 | 6 | 7 => {
                let stride = short(&p.fmt, 12)?;
                if stride == 0
                    || stride != short(&p.fmt, 2)? * short(&p.fmt, 14)?.div_ceil(8)
                    || end % stride as u64 != 0
                    || stride > 16
                {
                    return None;
                }
                (Audio::Pcm(p.fmt, stride), end / stride as u64)
            }
            _ => {
                let d = stream::Compressed::index(&mut input, 0, end, None)?;
                let count = d.specs().1;
                (Audio::Coded(Box::new(d)), count as u64)
            }
        };
        Some((
            Self {
                input,
                audio,
                first_ms,
                rate,
                delay: 0,
            },
            count,
        ))
    }
    pub(crate) fn load(&mut self, m: &mut Media, n: usize) -> Option<()> {
        match &mut self.audio {
            Audio::Voice(t) => t.load(m, n),
            Audio::Pro(t) => t.load(&mut self.input, 0, m, n),
            Audio::Wma(t) => t.load(&mut self.input, 0, m, n),
            Audio::Coded(d) => d.load(&mut self.input, m, n),
            Audio::Pcm(fmt, stride) => {
                m.origin = n / 32768 * 32768;
                self.input
                    .seek(SeekFrom::Start((m.origin * *stride) as u64))
                    .ok()?;
                let mut data = Vec::new();
                self.input
                    .by_ref()
                    .take((32768 * *stride) as u64)
                    .read_to_end(&mut data)
                    .ok()?;
                m.samples.clear();
                m.wave(fmt, &data)
            }
        }
    }
}
fn sound(m: &mut Media, p: Parser, b: &[u8]) -> Option<()> {
    let mut audio = Vec::new();
    for (i, &(start, physical, _)) in p.track.entries.iter().enumerate() {
        let end = p.track.entries.get(i + 1).map_or(p.track.length, |e| e.0);
        audio.extend_from_slice(b.get(physical as usize..(physical + (end - start)) as usize)?);
    }
    match short(&p.fmt, 0)? {
        0x50 => mp3::decode(m, &audio),
        0x55 => mp3::decode(m, &audio),
        0x2000 => ac3::decode(m, &audio),
        _ => m.wave(&p.fmt, &audio),
    }
}

#[derive(Clone, Copy)]
struct Picture {
    start: u64,
    end: u64,
    // Nearest independent frame and the frame supplying these pixels.
    anchor: usize,
    source: usize,
    distance: usize,
    future: Option<usize>,
}
struct Pictures {
    offsets: Vec<Picture>,
    display: Vec<usize>,
    timeline: Timeline,
    fps: f64,
    w: usize,
    h: usize,
    second: bool,
    vc1: Option<wmv::vc1::Sequence>,
}
impl Pictures {
    fn new(p: &mut Parser, audio_start: Option<usize>) -> Option<Self> {
        let mut frames = p.pictures.take()?;
        if frames.is_empty() || frames.windows(2).any(|v| v[0].1 >= v[1].1) {
            return None;
        }
        let fps = if frames.len() > 1 {
            1000. * (frames.len() - 1) as f64 / (frames.last()?.1 - frames.first()?.1) as f64
        } else {
            25.
        };
        // An empty byte range represents black before the first picture.
        if let Some(t) = audio_start.filter(|&t| t < frames[0].1) {
            frames.insert(0, (0, t, 0, true, false));
        }
        let (timeline, _) = Timeline::ordered(
            frames.iter().map(|f| f.1 as f64 / 1000.).collect(),
            1. / fps,
        )?;
        let mut offsets = Vec::<Picture>::with_capacity(frames.len());
        // Decode the future anchor before its dependent B pictures. Keep
        // each B run ahead of that anchor on the presentation timeline.
        let mut display = Vec::with_capacity(frames.len());
        let mut anchor = 0;
        let mut prior = 0;
        let mut distance = 0;
        let mut held = None;
        for (i, (start, _, end, key, bidir)) in frames.into_iter().enumerate() {
            if bidir {
                if held.is_none() {
                    return None;
                }
                display.push(i);
            } else {
                if let Some(old) = held.take() {
                    display.push(old);
                }
                if start == end {
                    display.push(i)
                } else {
                    held = Some(i);
                }
                prior = anchor;
                if key {
                    anchor = i;
                    distance = 0;
                } else {
                    distance += 1;
                }
            }
            let source = offsets
                .last()
                .filter(|p| p.start == start && p.end == end)
                .map_or(i, |p| p.source);
            offsets.push(Picture {
                start,
                end,
                anchor: if bidir { prior } else { anchor },
                source,
                distance,
                future: held.filter(|_| bidir),
            });
        }
        if let Some(old) = held {
            display.push(old);
        }
        Some(Self {
            offsets,
            display,
            timeline,
            fps,
            w: le(&p.fmt, 0)?,
            h: le(&p.fmt, 4)?,
            vc1: if p.fmt.get(27..31)? == b"WVC1" {
                Some(wmv::vc1::Sequence::wvc1(
                    p.fmt.get(51..)?,
                    le(&p.fmt, 0)?,
                    le(&p.fmt, 4)?,
                )?)
            } else if p.fmt[30] == b'3' {
                Some(wmv::vc1::Sequence::wmv3(p.fmt.get(51..)?)?)
            } else {
                None
            },
            second: p.fmt[30] == b'2',
        })
    }
    fn show(
        &self,
        m: &mut Media,
        data: &[u8],
        decoder: &mut wmv::Decoder,
        distance: usize,
    ) -> Option<()> {
        m.dimensions(self.w, self.h, self.fps)?;
        m.room()?;
        m.timeline = self.timeline.clone();
        if data.is_empty() {
            m.frames.push(vec![0; self.w * self.h * 3]);
            return Some(());
        }
        let pixels = if let Some(sequence) = self.vc1 {
            sequence.render(data, self.w, self.h, decoder, distance)?
        } else {
            decoder.decode(data, self.second, self.w, self.h, distance)?
        };
        m.yuv(&pixels, b"420")?;
        Some(())
    }
}
fn silent_samples(audio: usize, video: usize, rate: u32) -> Option<usize> {
    usize::try_from((audio.saturating_sub(video) as u64 * rate as u64 + 500) / 1000).ok()
}
pub(crate) struct Video {
    pictures: Pictures,
    input: BufReader<Elementary>,
    audio: Option<(Reader, u64)>,
    current: Option<usize>,
    decoded_from: usize,
    decoder: wmv::Decoder,
}
impl Video {
    pub(crate) fn open(path: &Path, file: &mut BufReader<File>) -> Option<(Self, u64)> {
        let mut p = Parser::parse(&mut *file, true)?;
        file.rewind().ok()?;
        let mut audio = Reader::open(path, file);
        if let Some((a, count)) = &mut audio {
            a.delay = silent_samples(a.first_ms, p.first_ms?, a.rate)?;
            *count = count.checked_add(a.delay as u64)?;
        }
        let pictures = Pictures::new(&mut p, audio.as_ref().map(|a| a.0.first_ms))?;
        let n = pictures.offsets.len();
        let input = BufReader::new(Elementary::open(path, p.track)?);
        Some((
            Self {
                pictures,
                input,
                audio,
                current: None,
                decoded_from: 0,
                decoder: Default::default(),
            },
            n as u64,
        ))
    }
    pub(crate) fn duration(&self, m: &Media) -> f64 {
        self.pictures.timeline.duration(0, self.pictures.fps).max(
            self.audio
                .as_ref()
                .map_or(0., |a| a.1 as f64 / m.rate as f64),
        )
    }
    pub(crate) fn sample(&mut self, m: &mut Media, n: usize) -> Option<()> {
        if let Some((audio, count)) = &mut self.audio {
            if (n as u64) < *count && (n < m.origin || n - m.origin >= m.samples.len()) {
                if n < audio.delay {
                    m.rate = audio.rate;
                    m.origin = n;
                    m.samples = vec![[0.; 2]; 32768.min(audio.delay - n)];
                } else {
                    audio.load(m, n - audio.delay)?;
                    m.origin = m.origin.checked_add(audio.delay)?;
                }
            }
        }
        Some(())
    }
    pub(crate) fn load(&mut self, m: &mut Media, n: usize) -> Option<()> {
        let target = *self.pictures.offsets.get(*self.pictures.display.get(n)?)?;
        if self.current == Some(target.source) {
            return Some(());
        }
        // The just-displayed B picture already required this anchor.
        // Present it directly without decoding the entire GOP again.
        if self.current.and_then(|i| self.pictures.offsets[i].future) == Some(target.source) {
            let pixels = self
                .decoder
                .anchor_pixels(self.pictures.w, self.pictures.h)?;
            m.frames.clear();
            m.yuv(&pixels, b"420")?;
            self.current = Some(target.source);
            return Some(());
        }
        if self.current.is_none() {
            self.sample(m, 0)?
        }
        let first = self
            .current
            .take()
            .filter(|&i| {
                self.decoded_from <= target.anchor && i >= target.anchor && i < target.source
            })
            .map_or_else(
                || {
                    self.decoded_from = target.anchor;
                    self.decoder = Default::default();
                    target.anchor
                },
                |i| i + 1,
            );
        let mut data = Vec::new();
        for i in first..=target.source {
            index::active()?;
            let pic = self.pictures.offsets[i];
            if pic.source != i || (i != target.source && pic.future.is_some()) {
                continue;
            }
            let len = usize::try_from(pic.end - pic.start).ok()?;
            if len > 32 * 1024 * 1024 {
                return None;
            }
            self.input.seek(SeekFrom::Start(pic.start)).ok()?;
            data.resize(len, 0);
            self.input.read_exact(&mut data).ok()?;
            m.frames.clear();
            self.pictures
                .show(m, &data, &mut self.decoder, pic.distance)?;
        }
        self.current = Some(target.source);
        Some(())
    }
}
pub(crate) fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
    let audio = Parser::parse(b, false);
    let audio_start = audio.as_ref().and_then(Parser::audio_start);
    let mut ok = false;
    if let Some(a) = audio {
        sound(m, a, b)?;
        ok = true
    }
    if let Some(mut p) = Parser::parse(b, true) {
        if let Some(t) = audio_start {
            let delay = silent_samples(t, p.first_ms?, m.rate)?;
            let size = m.samples.len().checked_add(delay)?;
            if size > LIMIT / 8 {
                return None;
            }
            m.samples.resize(size, [0.; 2]);
            m.samples.rotate_right(delay);
        }
        let pictures = Pictures::new(&mut p, audio_start)?;
        let mut data = Vec::new();
        for (i, &(start, pos, _)) in p.track.entries.iter().enumerate() {
            let end = p.track.entries.get(i + 1).map_or(p.track.length, |e| e.0);
            data.extend_from_slice(b.get(pos as usize..(pos + end - start) as usize)?);
        }
        let base = m.frames.len();
        let mut decoder = wmv::Decoder::default();
        for (i, pic) in pictures.offsets.iter().enumerate() {
            index::active()?;
            if pic.source != i {
                m.room()?;
                m.frames.push(m.frames.last()?.clone());
            } else {
                pictures.show(
                    m,
                    data.get(pic.start as usize..pic.end as usize)?,
                    &mut decoder,
                    pic.distance,
                )?;
            }
            ok = true;
        }
        if pictures.display.iter().enumerate().any(|(n, &i)| n != i) {
            let mut decoded = m.frames.split_off(base);
            for index in pictures.display {
                m.frames.push(std::mem::take(decoded.get_mut(index)?));
            }
        }
    }
    ok.then_some(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn parser() -> Parser {
        Parser {
            first_ms: None,
            frame_prefix: None,
            startup: [None; 3],
            pictures: None,
            id: 1,
            fmt: vec![],
            track: Track::default(),
            remaining: 0,
            size: 0,
        }
    }
    #[test]
    fn compressed_subpayloads() {
        let mut p = parser();
        let b = [
            0, 0x55, 0, 0, 0, 0, 0, 0, 1, 0, 10, 1, 20, 2, 9, 8, 3, 7, 6, 5,
        ];
        p.packet(1 << 34, &b).unwrap();
        assert_eq!(
            p.track.entries,
            [(0, (1 << 34) + 14, 0), (2, (1 << 34) + 17, 0)]
        );
        assert_eq!(p.track.length, 5);
        assert!(parser().packet(0, &b[..19]).is_none());
    }
    #[test]
    fn fragmented_object_requires_contiguous_offsets() {
        let mut p = parser();
        let mut b = [
            0, 0x55, 0, 0, 0, 0, 0, 0, 1, 0, 0, 8, 4, 0, 0, 0, 0, 0, 0, 0, 1, 2,
        ];
        p.packet(0, &b).unwrap();
        assert_eq!(p.remaining, 2);
        b[10] = 1;
        assert!(p.packet(22, &b).is_none());
        b[10] = 2;
        p.packet(22, &b).unwrap();
        assert_eq!(p.remaining, 0);
    }
}
