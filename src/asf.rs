use crate::system::MediaFile as File;
// Microsoft ASF 01.20.05 sections 3, 5.2 and 9.
// Map selected payloads to the existing seekable elementary stream.
use super::{
    demux::Input,
    pieces::{Elementary, Track},
    *,
};
use std::{
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
};
mod quick;
#[cfg(test)]
pub(super) use quick::{audible, late, offset};
pub(super) use quick::{follow, partly, quick, reach, read_rest};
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
/// Bytes of a block of Windows Media Audio that an index needs.
const HEAD: usize = 5;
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
/// The pictures or the sound of a file.
#[derive(Clone)]
struct Parser {
    /// The latest presentation time.
    last_ms: usize,
    /// Reading began inside a file, and nothing useful has come yet.
    waiting: bool,
    /// What belongs to complete objects: entries, bytes and pictures.
    complete: (usize, u64, usize),
    /// The first bytes of each block of sound.
    heads: Vec<[u8; HEAD]>,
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

    fn new(id: usize, fmt: Vec<u8>, video: bool) -> Self {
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
    fn windows_audio(&self) -> bool {
        matches!(short(&self.fmt, 0), Some(0x160 | 0x161)) && self.pictures.is_none()
    }
    fn add(&mut self, offset: u64, data: &[u8]) -> Option<()> {
        let len = data.len();
        if len == 0 || self.track.entries.len() >= 4_000_000 {
            return None;
        }
        if self.windows_audio()
            && let Some(stride @ HEAD..) = short(&self.fmt, 12)
        {
            // A block may continue in the next packet.
            let from = self.track.length as usize;
            let mut at = 0;
            while at < len {
                let (block, inside) = ((from + at) / stride, (from + at) % stride);
                if inside < HEAD {
                    self.heads.resize(block + 1, [0; HEAD]);
                    let n = (HEAD - inside).min(len - at);
                    self.heads[block][inside..inside + n].copy_from_slice(&data[at..at + n])
                }
                at += stride - inside
            }
        }
        self.track.entries.push((self.track.length, offset, 0));
        self.track.length += len as u64;
        if self.remaining == 0 {
            let pictures = self.pictures.as_ref().map_or(0, Vec::len);
            self.complete = (self.track.entries.len(), self.track.length, pictures)
        }
        Some(())
    }
    fn picture(&mut self, stream: usize, time: usize, payload: &[u8], size: usize) -> Option<()> {
        self.last_ms = self.last_ms.max(time);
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
            if let Some(d) = vc1(&self.fmt) {
                let kind = d.kind(payload);
                bidir = kind == Some(3);
                predicted = kind == Some(2)
            }
            let key = stream & 128 != 0 && !predicted;
            if !key && v.is_empty() {
                return None;
            }
            let start = self.track.length;
            let end = start.checked_add(size as u64)?;
            v.push((start, time, end, key && !bidir, bidir));
        }
        Some(())
    }
    /// Whether an object is a picture that needs no other one.
    fn key(&self, stream: usize, payload: &[u8]) -> bool {
        let kind = vc1(&self.fmt).map(|d| d.kind(payload));
        stream & 128 != 0 && kind.is_none_or(|k| k == Some(1))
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
            if self.waiting {
                // Sound can begin with any object, pictures with a key one.
                if n != 1 && offset != 0 || self.pictures.is_some() && !self.key(stream, payload) {
                    continue;
                }
                self.waiting = false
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
                    self.add(start, part)?;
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
                            let kind = vc1(&self.fmt)?.kind(&[0, 0, 1, 13, byte])?;
                            frame.4 = kind == 3;
                            frame.3 &= kind == 1;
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
                self.add(pos, payload)?;
            }
        }
        b.is_empty().then_some(())
    }
}
/// Reads the pictures and the sound of a file packet by packet.
#[derive(Clone)]
struct Film {
    /// Nothing once a packet did not follow the rules.
    video: Option<Parser>,
    audio: Option<Parser>,
    /// The first packet, their size and how many there are.
    base: u64,
    size: usize,
    count: u64,
    /// The next packet.
    next: u64,
}
type Get<'a> = &'a mut dyn FnMut(u64, usize) -> Option<Vec<u8>>;
impl Film {
    fn open(get: Get) -> Option<Self> {
        let h = get(0, 30)?;
        if h[..16] != HEADER {
            return None;
        }
        let pos = q(&h, 16)?;
        if !(30..=16 * 1024 * 1024).contains(&pos) {
            return None;
        }
        let header = get(30, pos as usize - 30)?;
        let mut b = &header[..];
        let mut size = 0;
        let (mut video, mut audio) = (None, None);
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
            } else if obj[..16] == STREAM && obj.get(24..40)? == VIDEO && video.is_none() {
                video = Self::stream(obj, true)?
            } else if obj[..16] == STREAM && obj.get(24..40)? == AUDIO && audio.is_none() {
                audio = Self::stream(obj, false)?
            }
        }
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
    fn step(&mut self, get: Get) -> Option<bool> {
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
    fn file(input: &mut Input) -> Option<[Option<Parser>; 2]> {
        input.read_ahead();
        Self::read(&mut |pos, n| Some(input.get(pos, n)?.to_vec()))
    }
    fn memory(b: &[u8]) -> Option<[Option<Parser>; 2]> {
        Self::read(&mut |pos, n| {
            let pos = usize::try_from(pos).ok()?;
            Some(b.get(pos..pos.checked_add(n)?)?.to_vec())
        })
    }
}
/// A stream of sound whose first bytes in every block are known already.
struct Peeks<'a> {
    heads: &'a [[u8; HEAD]],
    stride: u64,
    input: &'a mut BufReader<Elementary>,
    pos: u64,
}
impl Read for Peeks<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let at = (self.pos % self.stride.max(1)) as usize;
        let head = self.heads.get((self.pos / self.stride.max(1)) as usize);
        if let Some(head) = head
            && at + out.len() <= HEAD
        {
            out.copy_from_slice(&head[at..at + out.len()]);
            self.pos += out.len() as u64;
            return Ok(out.len());
        }
        self.input.seek(SeekFrom::Start(self.pos))?;
        let n = self.input.read(out)?;
        self.pos += n as u64;
        Ok(n)
    }
}
impl Seek for Peeks<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.pos = match to {
            SeekFrom::Start(n) => n,
            SeekFrom::Current(n) => self.pos.saturating_add_signed(n),
            SeekFrom::End(_) => self.input.seek(to)?,
        };
        Ok(self.pos)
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
    /// The sound goes on after what is known of it if it is `open`.
    fn new(path: &Path, p: Parser, open: bool) -> Option<(Self, u64)> {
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
                let t = wmapro::Track::known(&p.fmt, end, &mut input, 0, open)?;
                let n = t.count();
                (Audio::Pro(t), n as u64)
            }
            0x160 | 0x161 => {
                let mut peeks = Peeks {
                    heads: &p.heads,
                    stride: short(&p.fmt, 12)? as u64,
                    input: &mut input,
                    pos: 0,
                };
                let t = wma::Track::new(&p.fmt, end, &mut peeks, 0)?;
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
    future: Option<usize>,
}
// The decoder for WMV3 and WVC1 streams.
fn vc1(fmt: &[u8]) -> Option<wmv::vc1::Decoder> {
    if !matches!(fmt.get(27..31)?, b"WMV3" | b"WVC1") {
        return None;
    }
    wmv::vc1::Decoder::new(fmt.get(51..)?, le(fmt, 0)?, le(fmt, 4)?)
}
#[derive(Clone)]
enum Codec {
    Wmv(Box<mpeg4::Decoder>),
    Vc1(Box<wmv::vc1::Decoder>),
}
impl Codec {
    fn reset(&mut self) {
        match self {
            Self::Wmv(d) => d.reset(),
            Self::Vc1(d) => d.reset(),
        }
    }
}
struct Pictures {
    offsets: Vec<Picture>,
    display: Vec<usize>,
    timeline: Timeline,
    fps: f64,
    w: usize,
    h: usize,
    codec: Codec,
    /// Presentation times in milliseconds, in coding order.
    times: Vec<usize>,
}
impl Pictures {
    /// `black` is the time from which there is none before the first picture.
    /// Everything counts from `origin`.
    fn new(p: &mut Parser, black: Option<usize>, origin: usize) -> Option<Self> {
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
        if let Some(t) = black.filter(|&t| t < frames[0].1) {
            frames.insert(0, (0, t, 0, true, false));
        }
        let times: Vec<usize> = frames.iter().map(|f| f.1).collect();
        let starts: Option<Vec<f64>> = (times.iter())
            .map(|t| Some(t.checked_sub(origin)? as f64 / 1000.))
            .collect();
        let starts = starts?;
        let end = starts.last()? + 1. / fps;
        let timeline = Timeline::new(starts, end);
        let mut offsets = Vec::<Picture>::with_capacity(frames.len());
        // Decode the future anchor before its dependent B pictures. Keep
        // each B run ahead of that anchor on the presentation timeline.
        let mut display = Vec::with_capacity(frames.len());
        let mut anchor = 0;
        let mut prior = 0;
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
                future: held.filter(|_| bidir),
            });
        }
        if let Some(old) = held {
            display.push(old);
        }
        Some(Self {
            offsets,
            display,
            times,
            timeline,
            fps,
            w: le(&p.fmt, 0)?,
            h: le(&p.fmt, 4)?,
            codec: match p.fmt.get(27..31)? {
                b"WMV3" | b"WVC1" => Codec::Vc1(Box::new(vc1(&p.fmt)?)),
                tag => {
                    let version = if tag == b"WMV2" { 5 } else { 4 };
                    let d = mpeg4::Decoder::new(mpeg4::Flavour::Microsoft(version));
                    let mut d = d.sized([le(&p.fmt, 0)?, le(&p.fmt, 4)?]);
                    d.configure(p.fmt.get(51..).unwrap_or_default());
                    Codec::Wmv(Box::new(d))
                }
            },
        })
    }
    fn show(&self, m: &mut Media, data: &[u8], codec: &mut Codec) -> Option<()> {
        m.dimensions(self.w, self.h, self.fps)?;
        m.room()?;
        m.timeline = self.timeline.clone();
        if data.is_empty() {
            m.frames.push(vec![0; self.w * self.h * 3]);
            return Some(());
        }
        match codec {
            Codec::Vc1(d) => d.packet(m, data),
            Codec::Wmv(d) => {
                // A damaged picture gives way to the last one.
                if d.packet(m, data) != Some(true) {
                    d.show_last(m)?
                }
                Some(())
            }
        }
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
    codec: Codec,
    /// Only a part of the file is known so far.
    quick: Option<Box<quick::Quick>>,
}
/// Pictures with sound, or sound alone.
pub(crate) enum Known {
    Video(Box<Video>),
    Audio(Box<Reader>, u64),
}
pub(crate) fn open(path: &Path, input: &mut Input) -> Option<Known> {
    let [video, audio] = Film::file(input)?;
    let audio = audio.and_then(|p| Reader::new(path, p, false));
    let Some(p) = video else {
        return audio.map(|(a, n)| Known::Audio(Box::new(a), n));
    };
    Video::new(path, p, audio, None, false).map(|v| Known::Video(Box::new(v)))
}
impl Video {
    fn new(
        path: &Path,
        mut p: Parser,
        mut audio: Option<(Reader, u64)>,
        origin: Option<usize>,
        inside: bool,
    ) -> Option<Self> {
        let heard = audio.as_ref().map(|a| a.0.first_ms);
        let seen = p.first_ms?;
        let origin = origin.unwrap_or(heard.map_or(seen, |t| t.min(seen)));
        if let Some((a, count)) = &mut audio {
            a.delay = silent_samples(a.first_ms, origin, a.rate)?;
            *count = count.checked_add(a.delay as u64)?;
        }
        let pictures = Pictures::new(&mut p, heard.filter(|_| !inside), origin)?;
        let input = BufReader::new(Elementary::open(path, p.track)?);
        let codec = pictures.codec.clone();
        Some(Self {
            pictures,
            input,
            audio,
            current: None,
            decoded_from: 0,
            codec,
            quick: None,
        })
    }
    pub(crate) fn count(&self) -> usize {
        self.pictures.offsets.len()
    }
    pub(crate) fn duration(&self, m: &Media) -> f64 {
        let known = self.pictures.timeline.duration(0, self.pictures.fps).max(
            self.audio
                .as_ref()
                .map_or(0., |a| a.1 as f64 / m.rate as f64),
        );
        self.quick.as_ref().map_or(known, |q| q.duration(known))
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
        let n = n.min(self.count() - 1);
        let target = *self.pictures.offsets.get(*self.pictures.display.get(n)?)?;
        if self.current == Some(target.source) {
            return Some(());
        }
        // The just-displayed B picture already required this anchor.
        // Present it directly without decoding the entire GOP again.
        if self.current.and_then(|i| self.pictures.offsets[i].future) == Some(target.source) {
            m.frames.clear();
            match &self.codec {
                Codec::Vc1(d) => d.present_reference(m)?,
                Codec::Wmv(..) => return None,
            }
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
                    self.codec.reset();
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
            self.pictures.show(m, &data, &mut self.codec)?;
        }
        self.current = Some(target.source);
        Some(())
    }
}
pub(crate) fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
    let [video, audio] = Film::memory(b)?;
    let audio_start = audio.as_ref().and_then(Parser::audio_start);
    let mut ok = false;
    if let Some(a) = audio {
        sound(m, a, b)?;
        ok = true
    }
    if let Some(mut p) = video {
        let seen = p.first_ms?;
        if let Some(t) = audio_start {
            let delay = silent_samples(t, seen, m.rate)?;
            let size = m.samples.len().checked_add(delay)?;
            if size > LIMIT / 8 {
                return None;
            }
            m.samples.resize(size, [0.; 2]);
            m.samples.rotate_right(delay);
        }
        let pictures = Pictures::new(
            &mut p,
            audio_start,
            audio_start.map_or(seen, |t| t.min(seen)),
        )?;
        let mut data = Vec::new();
        for (i, &(start, pos, _)) in p.track.entries.iter().enumerate() {
            let end = p.track.entries.get(i + 1).map_or(p.track.length, |e| e.0);
            data.extend_from_slice(b.get(pos as usize..(pos + end - start) as usize)?);
        }
        let base = m.frames.len();
        let mut codec = pictures.codec.clone();
        for (i, pic) in pictures.offsets.iter().enumerate() {
            index::active()?;
            if pic.source != i {
                m.room()?;
                m.frames.push(m.frames.last()?.clone());
            } else {
                pictures.show(
                    m,
                    data.get(pic.start as usize..pic.end as usize)?,
                    &mut codec,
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
        Parser::new(1, vec![], false)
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
