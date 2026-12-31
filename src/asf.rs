// Map ASF payloads to a seekable elementary stream.
use crate::system::MediaFile as File;
// Microsoft ASF 01.20.05 sections 3, 5.2 and 9.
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
/// Start, length, end, key-frame flag and bidirectional prediction flag.
type PictureSpan = (u64, usize, u64, bool, bool);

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
    pictures: Option<Vec<PictureSpan>>,
    id: usize,
    track: Track,
    fmt: Vec<u8>,
    remaining: usize,
    size: usize,
}
mod headers;
mod packet;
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
struct AudioSource<'a> {
    fmt: Vec<u8>,
    heads: &'a [[u8; HEAD]],
    end: u64,
    open: bool,
}

impl AudioSource<'_> {
    fn pcm(self) -> Option<(Audio, u64)> {
        let end = self.end;
        let stride = short(&self.fmt, 12)?;
        if stride == 0
            || stride != short(&self.fmt, 2)? * short(&self.fmt, 14)?.div_ceil(8)
            || !end.is_multiple_of(stride as u64)
            || stride > 16
        {
            return None;
        }
        Some((Audio::Pcm(self.fmt, stride), end / stride as u64))
    }

    fn wma(self, input: &mut BufReader<Elementary>) -> Option<(Audio, u64)> {
        let mut peeks = Peeks {
            heads: self.heads,
            stride: short(&self.fmt, 12)? as u64,
            input,
            pos: 0,
        };
        let t = wma::Track::new(&self.fmt, self.end, &mut peeks, 0)?;
        let count = t.count();
        Some((Audio::Wma(t), count as u64))
    }
    fn read(self, input: &mut BufReader<Elementary>) -> Option<(Audio, u64)> {
        let Self { end, open, .. } = self;
        Some(match short(&self.fmt, 0)? {
            10 => {
                let t = wmavoice::Track::new(&self.fmt, end, input, 0)?;
                let n = t.count();
                (Audio::Voice(Box::new(t)), n as u64)
            }
            0x162 | 0x163 => {
                let t = wmapro::Track::known(&self.fmt, end, input, open)?;
                let n = t.count();
                (Audio::Pro(t), n as u64)
            }
            0x160 | 0x161 => return self.wma(input),
            1 | 3 | 6 | 7 => return self.pcm(),
            _ => {
                let d = stream::Compressed::index(input, 0, end, None)?;
                let count = d.specs().1;
                (Audio::Coded(Box::new(d)), count as u64)
            }
        })
    }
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
        let source = AudioSource {
            fmt: p.fmt,
            heads: &p.heads,
            end,
            open,
        };
        let (audio, count) = source.read(&mut input)?;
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
impl Parser {
    fn payload(&self, b: &[u8]) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        for (i, &(start, physical, _)) in self.track.entries.iter().enumerate() {
            let end = self
                .track
                .entries
                .get(i + 1)
                .map_or(self.track.length, |e| e.0);
            data.extend_from_slice(b.get(physical as usize..(physical + (end - start)) as usize)?);
        }
        Some(data)
    }
}

fn sound(m: &mut Media, p: Parser, b: &[u8]) -> Option<()> {
    let audio = p.payload(b)?;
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
mod pictures;
fn silent_samples(audio: usize, video: usize, rate: u32) -> Option<usize> {
    usize::try_from((audio.saturating_sub(video) as u64 * rate as u64 + 500) / 1000).ok()
}
#[derive(Default)]
struct Start {
    origin: Option<usize>,
    inside: bool,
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
    Video::new(path, p, audio, Start::default()).map(|v| Known::Video(Box::new(v)))
}
mod playback;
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
            m.samples.delay(delay);
        }
        let pictures = Pictures::new(
            &mut p,
            audio_start,
            audio_start.map_or(seen, |t| t.min(seen)),
        )?;
        let data = p.payload(b)?;
        pictures.decode(m, &data)?;
        ok = true;
    }
    ok.then_some(())
}
#[cfg(test)]
mod tests;
