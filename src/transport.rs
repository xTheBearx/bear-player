#[path = "asf.rs"]
pub(crate) mod asf;
// H.222.0 / ISO 13818-1. Reassemble PSI and PES payloads independently.
// Discontinuities are reported instead of splicing unrelated reference data.
use super::*;
use std::{
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::Path,
};
fn word(b: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize)
}
fn clock(b: &[u8]) -> Option<i64> {
    if b.len() < 5 || b[0] & b[2] & b[4] & 1 == 0 {
        return None;
    }
    Some(
        (((b[0] >> 1) & 7) as i64) << 30
            | ((word(b, 1)? >> 1) as i64) << 15
            | (word(b, 3)? >> 1) as i64,
    )
}
#[derive(Default)]
struct Psi(Vec<u8>);
impl Psi {
    fn push(&mut self, mut data: &[u8], start: bool) -> Option<Option<Vec<u8>>> {
        if start {
            let offset = 1 + *data.first()? as usize;
            data = data.get(offset..)?;
            self.0.clear();
        } else if self.0.is_empty() {
            return Some(None);
        }
        self.0.extend_from_slice(data);
        if self.0.len() < 3 {
            return Some(None);
        }
        let n = 3 + (word(&self.0, 1)? & 4095);
        if n < 12 || n > 1024 {
            return None;
        }
        if self.0.len() < n {
            return Some(None);
        }
        let mut section = std::mem::take(&mut self.0);
        section.truncate(n);
        let mut crc = !0u32;
        for &v in &section {
            crc ^= (v as u32) << 24;
            for _ in 0..8 {
                crc = (crc << 1) ^ if crc >> 31 != 0 { 0x04c11db7 } else { 0 };
            }
        }
        if crc != 0 {
            return None;
        }
        section.truncate(n - 4);
        Some(Some(section))
    }
}
#[derive(Default)]
struct Track {
    indexed: bool,
    physical: u64,
    length: u64,
    entries: Vec<(u64, u64, usize)>,
    pid: usize,
    kind: u8,
    cc: Option<u8>,
    packet: Vec<u8>,
    data: Vec<u8>,
    pts: Vec<i64>,
}
impl Track {
    fn finish(&mut self) -> Option<()> {
        let b = &self.packet;
        if b.is_empty() {
            return Some(());
        }
        if b.get(..3)? != [0, 0, 1] {
            return None;
        }
        let n = word(b, 4)?;
        let end = if n == 0 { b.len() } else { 6 + n };
        let (offset, stamp) = if *b.get(6)? & 0xc0 == 0x80 {
            if b[6] & 0x30 != 0 {
                return None;
            }
            let offset = 9 + *b.get(8)? as usize;
            (
                offset,
                if b[7] & 128 != 0 {
                    Some(clock(b.get(9..offset)?)?)
                } else {
                    None
                },
            )
        } else {
            // ISO 11172-1 PES stuffing and optional STD buffer scale/size.
            let mut i = 6;
            while *b.get(i)? == 255 {
                i += 1
            }
            if b[i] & 192 == 64 {
                i += 2
            }
            match *b.get(i)? {
                0x0f => (i + 1, None),
                0x20..=0x2f => (i + 5, Some(clock(&b[i..])?)),
                0x30..=0x3f => (i + 10, Some(clock(&b[i..])?)),
                _ => return None,
            }
        };
        if let Some(mut t) = stamp {
            if let Some(&last) = self.pts.last() {
                while t < last - (1 << 32) {
                    t += 1 << 33
                }
            }
            self.pts.push(t);
        }
        let offset = if self.pid == 0xbd { offset + 4 } else { offset };
        let bytes = b.get(offset..end)?;
        if !bytes.is_empty() {
            if self.indexed {
                if self.entries.len() >= 4_000_000 {
                    return None;
                }
                self.entries.push((self.length, self.physical, offset));
                self.length += bytes.len() as u64;
            } else {
                self.data.extend_from_slice(bytes)
            }
        }
        self.packet.clear();
        Some(())
    }
    fn push(&mut self, data: &[u8], start: bool, cc: u8, physical: u64) -> Option<()> {
        if let Some(last) = self.cc {
            if last == cc {
                return Some(());
            }
            if cc != (last + 1) & 15 {
                return None;
            }
        }
        self.cc = Some(cc);
        if start {
            self.finish()?;
            self.physical = physical;
        } else if self.packet.is_empty() {
            return Some(());
        }
        if self.packet.len() + data.len() > 64 << 20 {
            return None;
        }
        self.packet.extend_from_slice(data);
        Some(())
    }
}
pub(super) fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
    let (step, offset) = if b.first() == Some(&71) && b.get(188) == Some(&71) {
        (188, 0)
    } else if b.get(4) == Some(&71) && b.get(196) == Some(&71) {
        (192, 4)
    } else {
        return None;
    };
    if b.len() % step != 0 {
        return None;
    }
    let (audio, video) = packets(b, step, offset, b.len() as u64, false)?;
    render(m, audio, video)
}
fn packets(
    mut reader: impl Read,
    step: usize,
    offset: usize,
    size: u64,
    indexed: bool,
) -> Option<(Track, Track)> {
    let (mut pat, mut pmt) = (Psi::default(), Psi::default());
    let mut map = None;
    let mut audio = Track {
        indexed,
        ..Default::default()
    };
    let mut video = Track {
        indexed,
        ..Default::default()
    };
    let mut raw = vec![0; step];
    for physical in (0..size).step_by(step) {
        if physical % 4096 == 0 {
            index::active()?
        }
        reader.read_exact(&mut raw).ok()?;
        let p = &raw[offset..];
        if p[0] != 71 || p[1] & 128 != 0 || p[3] & 192 != 0 {
            return None;
        }
        if p[3] & 16 == 0 {
            continue;
        }
        let pid = word(p, 1)? & 8191;
        let start = p[1] & 64 != 0;
        let data = p.get(if p[3] & 32 != 0 { 5 + p[4] as usize } else { 4 }..)?;
        if pid == 0 {
            if let Some(section) = pat.push(data, start)? {
                if section[0] != 0 {
                    return None;
                }
                for pair in section.get(8..)?.chunks_exact(4) {
                    if word(pair, 0)? != 0 {
                        map = Some(word(pair, 2)? & 8191);
                        break;
                    }
                }
            }
        } else if Some(pid) == map {
            if let Some(section) = pmt.push(data, start)? {
                if section[0] != 2 {
                    return None;
                }
                let mut i = 12 + (word(&section, 10)? & 4095);
                while i < section.len() {
                    let mut kind = section[i];
                    let next = i + 5 + (word(&section, i + 3)? & 4095);
                    if kind == 6 {
                        let mut desc = section.get(i + 5..next)?;
                        while !desc.is_empty() {
                            let n = *desc.get(1)? as usize;
                            let tag = desc[0];
                            let payload = desc.get(2..2 + n)?;
                            if tag == 0x6a || tag == 5 && payload.starts_with(b"AC-3") {
                                kind = 0x81
                            }
                            if tag == 0x7a || tag == 5 && payload.starts_with(b"EAC3") {
                                kind = 0x87
                            }
                            desc = &desc[n + 2..]
                        }
                    }
                    let stream = word(&section, i + 1)? & 8191;
                    let dest = match kind {
                        0x1b | 1 | 2 => Some(&mut video),
                        0x81 | 0x87 | 0x0f | 3 | 4 => Some(&mut audio),
                        _ => None,
                    };
                    if let Some(dest) = dest
                        && dest.pid == 0
                    {
                        dest.pid = stream;
                        dest.kind = kind;
                    }
                    i = next;
                }
            }
        } else if pid == audio.pid {
            audio.push(data, start, p[3] & 15, physical)?
        } else if pid == video.pid {
            video.push(data, start, p[3] & 15, physical)?
        }
    }
    audio.finish()?;
    video.finish()?;
    Some((audio, video))
}
// Menu VOBs may also contain sound and motion. Decode only the first
// independently coded picture and leave audio playback untouched.
pub(super) fn menu_picture(data: &[u8]) -> Option<(Media, Vec<u8>)> {
    let (_, video) = packs(data, data.len() as u64, false)?;
    let start = video.data.windows(4).position(|w| w == [0, 0, 1, 0xb3])?;
    let seq = &video.data[start..];
    let dims = seq.get(4..7)?;
    let width = (dims[0] as usize) << 4 | (dims[1] >> 4) as usize;
    let height = ((dims[1] & 15) as usize) << 8 | dims[2] as usize;
    if width == 0 || height == 0 || width > 720 || height > 576 {
        return None;
    }
    let picture = seq.windows(4).position(|w| w == [0, 0, 1, 0])?;
    if seq.get(picture + 5)? >> 3 & 7 != 1 {
        return None;
    }
    let rest = &seq[picture + 4..];
    let end = rest
        .windows(4)
        .position(|w| w[..3] == [0, 0, 1] && matches!(w[3], 0 | 0xb3 | 0xb7 | 0xb8))
        .map_or(seq.len(), |i| picture + 4 + i);
    let mut media = Media::default();
    crate::mpeg::decode(&mut media, &seq[..end])?;
    (media.w == width && media.h == height && media.frames.len() == 1)
        .then_some((media, seq.to_vec()))
}

pub(super) fn program(m: &mut Media, data: &[u8]) -> Option<()> {
    let (audio, video) = packs(data, data.len() as u64, false)?;
    render(m, audio, video)
}
fn packs(mut reader: impl Read, size: u64, indexed: bool) -> Option<(Track, Track)> {
    let mut audio = Track {
        indexed,
        ..Default::default()
    };
    let mut video = Track {
        indexed,
        ..Default::default()
    };
    let mut substream = None;
    let mut pos = 0;
    let mut packet = Vec::new();
    while pos < size {
        index::active()?;
        let physical = pos;
        packet.resize(4, 0);
        reader.read_exact(&mut packet).ok()?;
        let id = *packet.strip_prefix(&[0, 0, 1])?.first()?;
        if id == 0xb9 {
            break;
        }
        packet.resize(6, 0);
        reader.read_exact(&mut packet[4..]).ok()?;
        let n = match id {
            0xba => match packet[4] {
                0x40..=0x7f => {
                    packet.resize(14, 0);
                    reader.read_exact(&mut packet[6..]).ok()?;
                    14 + (packet[13] as usize & 7)
                }
                0x20..=0x2f => 12,
                _ => return None,
            },
            0xbb..=0xff => 6 + word(&packet, 4)?,
            _ => return None,
        };
        let prefix = packet.len();
        packet.resize(n, 0);
        reader.read_exact(&mut packet[prefix..]).ok()?;
        pos += n as u64;
        let (track, kind) = match id {
            0xe0..=0xef => (&mut video, 2),
            0xc0..=0xdf => (&mut audio, 3),
            0xbd if packet.get(6).is_some_and(|v| v & 192 == 128) => {
                let number = *packet.get(9 + *packet.get(8)? as usize)?;
                if !(0x80..=0x87).contains(&number) || *substream.get_or_insert(number) != number {
                    continue;
                }
                (&mut audio, 0x81)
            }
            _ => continue,
        };
        if track.pid == 0 {
            track.pid = id as usize;
            track.kind = kind
        }
        if track.pid == id as usize {
            track.physical = physical;
            track.packet.extend_from_slice(&packet);
            track.finish()?;
        }
    }
    Some((audio, video))
}
fn render(m: &mut Media, audio: Track, video: Track) -> Option<()> {
    match video.kind {
        0 => (),
        1 | 2 => crate::mpeg::decode(m, &video.data)?,
        0x1b => avc::annex(m, &video.data)?,
        _ => return None,
    }
    match audio.kind {
        0 => (),
        0x0f => aac::decode(m, &audio.data)?,
        0x81 | 0x87 => ac3::decode(m, &audio.data)?,
        3 | 4 => mp3::decode(m, &audio.data)?,
        _ => return None,
    }
    if video.pts.len() == m.frames.len() && !video.pts.is_empty() {
        m.timeline = Timeline::ordered(
            video.pts.iter().map(|&t| t as f64 / 90000.).collect(),
            1. / m.fps,
        )?
        .0;
    }
    if let (Some(&v), Some(&a)) = (video.pts.iter().min(), audio.pts.first()) {
        let shift = ((a - v) as f64 * m.rate as f64 / 90000.).round() as i64;
        if shift.unsigned_abs() > m.rate as u64 * 30 {
            return None;
        }
        if shift < 0 {
            m.samples.drain(..(-shift as usize).min(m.samples.len()));
        } else {
            m.samples
                .splice(..0, std::iter::repeat_n([0.; 2], shift as usize));
        }
    }
    Some(())
}

// Expose one elementary stream as a seekable file. A checkpoint describes
// an entire PES, independent of how many TS packets carry its payload.
trait Source: Read + Seek + Send {}
impl<T: Read + Seek + Send> Source for T {}
fn source(path: &Path) -> Option<(Box<dyn Source>, Vec<(f64, String)>)> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ifo") || e.eq_ignore_ascii_case("dvd"))
    {
        let (d, c) = dvd::Disc::open(path)?;
        Some((Box::new(d), c))
    } else {
        Some((Box::new(File::open(path).ok()?), vec![]))
    }
}
struct Elementary {
    file: BufReader<Box<dyn Source>>,
    track: Track,
    step: usize,
    pos: u64,
    cache: Vec<u8>,
    base: u64,
}
impl Elementary {
    fn open(path: &Path, track: Track, step: usize) -> Option<Self> {
        Some(Self {
            file: BufReader::new(source(path)?.0),
            track,
            step,
            pos: 0,
            cache: Vec::new(),
            base: 0,
        })
    }
    fn refill(&mut self) -> Option<()> {
        let i = self
            .track
            .entries
            .partition_point(|e| e.0 <= self.pos)
            .checked_sub(1)?;
        let (base, physical, mut skip) = self.track.entries[i];
        let end = self
            .track
            .entries
            .get(i + 1)
            .map_or(self.track.length, |v| v.0);
        let n = usize::try_from(end - base).ok()?;
        self.base = base;
        self.cache.clear();
        if self.step == 0 {
            self.file
                .seek(SeekFrom::Start(physical + skip as u64))
                .ok()?;
            self.cache.resize(n, 0);
            self.file.read_exact(&mut self.cache).ok()?;
        } else {
            self.file.seek(SeekFrom::Start(physical)).ok()?;
            let mut pkt = [0; 192];
            while self.cache.len() < n {
                let raw = &mut pkt[..self.step];
                self.file.read_exact(raw).ok()?;
                let p = &raw[self.step - 188..];
                if p[0] != 71 {
                    return None;
                }
                if p[3] & 16 == 0 || word(p, 1)? & 8191 != self.track.pid {
                    continue;
                }
                let data = p.get(if p[3] & 32 != 0 { 5 + p[4] as usize } else { 4 }..)?;
                let offset = skip.min(data.len());
                skip -= offset;
                let data = &data[offset..];
                self.cache
                    .extend_from_slice(&data[..data.len().min(n - self.cache.len())]);
            }
        }
        Some(())
    }
}
impl Read for Elementary {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.track.length || out.is_empty() {
            return Ok(0);
        }
        if self.pos < self.base || self.pos >= self.base + self.cache.len() as u64 {
            self.refill().ok_or(io::ErrorKind::InvalidData)?;
        }
        let data = &self.cache[(self.pos - self.base) as usize..];
        let n = data.len().min(out.len());
        out[..n].copy_from_slice(&data[..n]);
        self.pos += n as u64;
        Ok(n)
    }
}
impl Seek for Elementary {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.pos = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.track.length.checked_add_signed(n),
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.pos)
    }
}
enum Video {
    Mpeg(Box<mpeg::Indexed>),
    Avc(Box<movie::Movie>),
}
pub(super) struct System {
    pub(super) chapters: Vec<(f64, String)>,
    video: Option<(Video, Elementary)>,
    audio: Option<(stream::Compressed, BufReader<Elementary>)>,
    pub(crate) count: usize,
    shift: i64,
    samples: usize,
}
impl System {
    pub(super) fn open(path: &Path) -> Option<Media> {
        let (mut source, chapters) = source(path)?;
        let len = source.seek(SeekFrom::End(0)).ok()?;
        source.rewind().ok()?;
        let mut file = BufReader::new(source);
        let mut h = [0; 197];
        file.read_exact(&mut h).ok()?;
        file.rewind().ok()?;
        let (step, (audio, video)) = if h.starts_with(&[0, 0, 1, 186]) {
            (0, packs(file, len, true)?)
        } else if h[0] == 71 && h[188] == 71 && len % 188 == 0 {
            (188, packets(file, 188, 0, len, true)?)
        } else if h[4] == 71 && h[196] == 71 && len % 192 == 0 {
            (192, packets(file, 192, 4, len, true)?)
        } else {
            return None;
        };
        let mut m = Media::default();
        let pts = video.pts.clone();
        let mut count = 0;
        let delta = match (pts.iter().min(), audio.pts.first()) {
            (Some(v), Some(a)) => a - v,
            _ => 0,
        };
        let video = if video.kind != 0 {
            let mut r = Elementary::open(path, video, step)?;
            let d = if r.track.kind == 0x1b {
                let d = movie::Movie::annex(&mut m, &mut r)?;
                count = d.frame_count();
                Video::Avc(Box::new(d))
            } else {
                let d = mpeg::Indexed::scan(&mut r)?;
                count = d.count();
                Video::Mpeg(Box::new(d))
            };
            Some((d, r))
        } else {
            None
        };
        let mut samples = 0;
        let audio = if audio.kind != 0 {
            let end = audio.length;
            let mut r = BufReader::new(Elementary::open(path, audio, step)?);
            let d = stream::Compressed::index(&mut r, 0, end, None)?;
            let (rate, n) = d.specs();
            samples = n;
            m.rate = rate as u32;
            Some((d, r))
        } else {
            None
        };
        if count == 0 && samples == 0 || delta.unsigned_abs() > 30 * 90000 {
            return None;
        }
        let shift = (delta as f64 * m.rate as f64 / 90000.).round() as i64;
        let mut s = Self {
            chapters,
            video,
            audio,
            count,
            shift,
            samples,
        };
        if count > 0 {
            s.image(&mut m, 0)?;
            if s.chapters.is_empty() && pts.len() == count {
                m.timeline = Timeline::ordered(
                    pts.iter().map(|&v| v as f64 / 90000.).collect(),
                    1. / m.fps,
                )?
                .0;
            }
        }
        if samples > 0 {
            s.sound(&mut m, 0)?
        }
        m.system = Some(Box::new(s));
        Some(m)
    }
    pub(super) fn duration(&self, m: &Media) -> f64 {
        m.timeline
            .duration(self.count, m.fps)
            .max((self.samples as i64 + self.shift) as f64 / m.rate as f64)
    }
    pub(super) fn image(&mut self, m: &mut Media, n: usize) -> Option<()> {
        let Some((d, r)) = &mut self.video else {
            return self.sound(m, n);
        };
        let n = n.min(self.count - 1);
        match d {
            Video::Avc(a) => a.video(r, m, n, false),
            Video::Mpeg(d) => d.load(r, m, n),
        }
    }
    pub(super) fn sound(&mut self, m: &mut Media, n: usize) -> Option<()> {
        let (d, r) = self.audio.as_mut()?;
        let pos = n as i128 - self.shift as i128;
        if pos < 0 || pos >= self.samples as i128 {
            m.origin = n;
            m.samples.clear();
            m.samples.resize(
                if pos < 0 {
                    (-pos).min(4096) as usize
                } else {
                    4096
                },
                [0.; 2],
            );
            return Some(());
        }
        d.load(r, m, pos as usize)?;
        let origin = m.origin as i64 + self.shift;
        if origin < 0 {
            m.samples.drain(..(-origin as usize).min(m.samples.len()));
        }
        m.origin = origin.max(0) as usize;
        Some(())
    }
}
