// Self-framing sound: MPEG audio layers, ADTS and Dolby Digital. Playback
// needs one checkpoint per 256 packets. Transform overlap and the MPEG bit
// reservoir are rebuilt from preceding packets after a random seek. Tags and
// damaged data between packets are passed over.
use super::*;
use std::io::{BufReader, Read, Seek, SeekFrom};
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// MPEG-1/2 Layer I or II.
    Low,
    Mp3,
    Adts,
    Dolby,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Format {
    kind: Kind,
    rate: usize,
    /// Sample frames per packet, before spectral band replication.
    unit: usize,
    /// Length of unpadded free format Layer III frames.
    free: usize,
}
impl Format {
    fn of(h: &[u8]) -> Option<(Self, usize)> {
        let new = |kind, rate, unit, len| {
            let free = 0;
            Some((
                Self {
                    kind,
                    rate,
                    unit,
                    free,
                },
                len,
            ))
        };
        if let Some((rate, len)) = ac3::header(h) {
            new(Kind::Dolby, rate, ac3::unit(h)?, len)
        } else if let Some((rate, len, table)) = mp2::header(h) {
            new(Kind::Low, rate, if table == 5 { 384 } else { 1152 }, len)
        } else if let Some((rate, len)) = mp3::header(h) {
            new(Kind::Mp3, rate, if rate >= 32000 { 1152 } else { 576 }, len)
        } else {
            let (i, _, _, len) = aac::header(h)?;
            new(Kind::Adts, aac::RATES[i], 1024 * aac::blocks(h), len)
        }
    }
    /// Packet length if the header continues this stream.
    fn len(&self, h: &[u8]) -> Option<usize> {
        if self.free > 0 {
            return Some(self.free + mp3::free(h).filter(|v| v.0 == self.rate)?.1);
        }
        let (mut f, len) = Self::of(h)?;
        f.free = self.free;
        (f == *self).then_some(len)
    }
}
fn read<R: Read + Seek>(f: &mut R, pos: u64, n: usize) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(pos)).ok()?;
    let mut b = vec![0; n];
    f.read_exact(&mut b).ok()?;
    Some(b)
}
/// Length of an ID3, APE or Lyrics3 tag at this position.
fn tag<R: Read + Seek>(f: &mut R, pos: u64, end: u64) -> Option<u64> {
    let h = read(f, pos, end.checked_sub(pos)?.min(32) as usize)?;
    if h.starts_with(b"ID3") {
        return mp3::offset(&h).map(|n| n as u64);
    }
    if h.starts_with(b"TAG") {
        return Some(if h.starts_with(b"TAG+") { 227 } else { 128 });
    }
    if h.starts_with(b"APETAGEX") {
        let len = le(&h, 12)? as u64 + if *h.get(23)? & 32 != 0 { 32 } else { 0 };
        // A zero-length tag would leave both indexing and playback stuck.
        return (len > 0).then_some(len);
    }
    None
}
const HEAD: usize = 7;
pub(super) struct Compressed {
    format: Format,
    end: u64,
    unit: usize,
    rate: usize,
    frames: usize,
    /// Encoder delay and padding, removed from the output.
    skip: usize,
    trim: usize,
    anchors: Vec<u64>,
    next: usize,
    pos: u64,
    mp: mp3::Decoder,
    layer2: mp2::Decoder,
    dolby: Box<ac3::Decoder>,
    ad: aac::Decoder,
}
impl Compressed {
    pub(super) fn specs(&self) -> (usize, usize) {
        (self.rate, self.count())
    }
    pub(super) fn count(&self) -> usize {
        (self.frames * self.unit).saturating_sub(self.skip + self.trim)
    }
    // Length of a packet with its dependent Dolby substreams. The reader is
    // immediately after the header and is left at the end of the packet, so
    // that indexing stays within the existing buffer.
    fn span<R: Read + Seek>(&self, f: &mut BufReader<R>, pos: u64, h: &[u8]) -> Option<usize> {
        let mut n = self.format.len(h)?;
        let mut skip = n.checked_sub(HEAD)?;
        let mut id = 0;
        loop {
            if pos + n as u64 > self.end {
                return None;
            }
            f.seek_relative(skip as i64).ok()?;
            if self.format.kind != Kind::Dolby || pos + (n + HEAD) as u64 > self.end {
                return Some(n);
            }
            let mut next = [0; HEAD];
            f.read_exact(&mut next).ok()?;
            let Some(bytes) = ac3::extension_size(&next, id, self.format.rate, self.format.unit)
            else {
                f.seek_relative(-(HEAD as i64)).ok()?;
                return Some(n);
            };
            n += bytes;
            skip = bytes - HEAD;
            id += 1;
        }
    }
    /// The next packet at or after `pos`.
    fn locate<R: Read + Seek>(&self, f: &mut BufReader<R>, mut pos: u64) -> Option<(u64, usize)> {
        while pos + HEAD as u64 <= self.end {
            index::active()?;
            let h = read(f, pos, HEAD)?;
            if self.format.len(&h).is_some() {
                return Some((pos, self.span(f, pos, &h)?));
            }
            pos = match tag(f, pos, self.end) {
                Some(n) => pos.checked_add(n)?,
                None => resync(f, pos + 1, self.end, Some(self.format))?,
            };
        }
        None
    }
    pub(super) fn index<R: Read + Seek>(
        f: &mut BufReader<R>,
        base: u64,
        end: u64,
        cache: Option<index::Cache>,
    ) -> Option<Self> {
        let (format, mut pos) = Self::start(f, base, end)?;
        let mut s = Self::new(format, pos, end);
        if format.kind == Kind::Mp3
            && let Some((at, n)) = s.locate(f, pos)
            && let Some((skip, trim)) = mp3::gapless(&read(f, at, n)?)
        {
            pos = at + n as u64;
            (s.skip, s.trim) = (skip, trim);
        }
        if let Some((frames, points)) = Self::checkpoints(cache.as_ref(), base, pos, end) {
            s.frames = frames;
            s.anchors = points;
        } else {
            s.scan(f, pos)?;
            if let Some(cache) = cache {
                cache.write(std::iter::once(s.frames as u64).chain(s.anchors.iter().copied()))
            }
        }
        if format.kind == Kind::Adts {
            s.check_replication(f)?;
        }
        s.pos = *s.anchors.first()?;
        (s.count() > 0).then_some(s)
    }

    fn start<R: Read + Seek>(f: &mut BufReader<R>, base: u64, end: u64) -> Option<(Format, u64)> {
        let mut pos = base;
        while let Some(n) = tag(f, pos, end) {
            pos = pos.checked_add(n).filter(|p| *p < end)?
        }
        let (format, _) =
            match Format::of(&read(f, pos, HEAD)?).or_else(|| free_format(f, pos, end)) {
                Some(v) => v,
                None => {
                    pos = resync(f, pos + 1, end, None)?;
                    Format::of(&read(f, pos, HEAD)?)?
                }
            };
        Some((format, pos))
    }

    fn new(format: Format, pos: u64, end: u64) -> Self {
        Self {
            format,
            unit: format.unit,
            rate: format.rate,
            frames: 0,
            skip: 0,
            trim: 0,
            end,
            anchors: vec![],
            next: 0,
            pos,
            mp: Default::default(),
            layer2: Default::default(),
            dolby: Default::default(),
            ad: Default::default(),
        }
    }

    fn checkpoints(
        cache: Option<&index::Cache>,
        base: u64,
        pos: u64,
        end: u64,
    ) -> Option<(usize, Vec<u64>)> {
        let words = cache?.read()?;
        let (&n, points) = words.split_first()?;
        (n > 0
            && n <= (end - base) / HEAD as u64
            && points.len() == n.div_ceil(256) as usize
            && points.first()? >= &pos
            && points.last()? < &end
            && points.windows(2).all(|v| v[0] < v[1]))
        .then(|| (n as usize, points.to_vec()))
    }

    fn scan<R: Read + Seek>(&mut self, f: &mut BufReader<R>, mut pos: u64) -> Option<()> {
        f.seek(SeekFrom::Start(pos)).ok()?;
        while pos + HEAD as u64 <= self.end {
            let checkpoint = self.frames.is_multiple_of(256);
            if checkpoint {
                index::active()?;
            }
            let mut h = [0; HEAD];
            f.read_exact(&mut h).ok()?;
            let (at, len) = if let Some(n) = self.span(f, pos, &h) {
                (pos, n)
            } else {
                let Some((p, n)) = self.locate(f, pos) else {
                    break;
                };
                f.seek(SeekFrom::Start(p + n as u64)).ok()?;
                (p, n)
            };
            if checkpoint {
                self.anchors.push(at);
            }
            pos = at + len as u64;
            self.frames += 1;
        }
        Some(())
    }

    fn check_replication<R: Read + Seek>(&mut self, f: &mut BufReader<R>) -> Option<()> {
        // The first sound packet tells whether bands are replicated.
        let mut p = *self.anchors.first()?;
        for _ in 0..4.min(self.frames) {
            let Some((at, n)) = self.locate(f, p) else {
                break;
            };
            if self
                .ad
                .adts(&read(f, at, n)?, &mut crate::Pcm::default())
                .is_some()
            {
                break;
            }
            p = at + n as u64;
        }
        if self.ad.enhanced {
            self.unit *= 2;
            self.rate *= 2;
        }
        self.reset();
        Some(())
    }
    fn reset(&mut self) {
        self.mp = Default::default();
        self.layer2.reset();
        *self.dolby = Default::default();
        self.ad.restart();
    }
    pub(super) fn load<R: Read + Seek>(
        &mut self,
        f: &mut BufReader<R>,
        m: &mut Media,
        n: usize,
    ) -> Option<()> {
        let target = (n + self.skip) / self.unit;
        if target != self.next {
            self.reset();
            let warm = target.saturating_sub(match self.format.kind {
                Kind::Adts if self.ad.adaptive() => target,
                Kind::Adts => 2,
                Kind::Dolby => ac3::preroll(self.unit),
                Kind::Low => 2,
                Kind::Mp3 => 48,
            });
            self.next = warm / 256 * 256;
            self.pos = self.anchors[self.next / 256];
            while self.next < warm {
                let (at, len) = self.locate(f, self.pos)?;
                self.pos = at + len as u64;
                self.next += 1
            }
        }
        m.rate = self.rate as u32;
        m.samples.clear();
        while self.next < self.frames.min(target + 12) {
            index::active()?;
            let (at, len) = self.locate(f, self.pos)?;
            let b = read(f, at, len)?;
            let before = m.samples.len();
            let result = match self.format.kind {
                Kind::Dolby => self.dolby.frame(&b, &mut m.samples),
                Kind::Low => self.layer2.frame(&b, &mut m.samples),
                Kind::Mp3 => self.mp.frame(&b, &mut m.samples),
                Kind::Adts => self.ad.adts(&b, &mut m.samples),
            };
            if self.next < target {
                m.samples.clear()
            } else if result.is_none() || m.samples.len() != before + self.unit {
                if !m.recovery {
                    return None;
                }
                m.samples.truncate(before);
                m.samples.resize(before + self.unit);
                m.recovered += 1;
                // Keep the MP3 bit reservoir for subsequent dependent frames.
                let mut mp = std::mem::take(&mut self.mp);
                mp.reset_signal();
                self.reset();
                self.mp = mp;
            }
            self.pos = at + len as u64;
            self.next += 1
        }
        let first = target * self.unit;
        m.samples
            .remove_front(self.skip.saturating_sub(first).min(m.samples.len()));
        m.origin = first.saturating_sub(self.skip);
        m.samples.truncate(self.count().saturating_sub(m.origin));
        (!m.samples.is_empty()).then_some(())
    }
}
// Look for two matching packets in a row, or one which ends the file.
fn resync<R: Read + Seek>(
    f: &mut BufReader<R>,
    mut pos: u64,
    end: u64,
    format: Option<Format>,
) -> Option<u64> {
    // A new stream may only hide behind a limited amount of other data.
    let limit = if format.is_some() {
        end
    } else {
        pos + (1 << 20)
    };
    while pos + (HEAD as u64) < end && pos < limit {
        index::active()?;
        let size = (end - pos).min(1 << 16) as usize;
        let b = read(f, pos, size)?;
        for i in 0..size - HEAD {
            if !matches!(b[i], 0xff | 11) {
                continue;
            }
            let mut fmt = format;
            let mut at = pos + i as u64;
            let mut good = 0;
            let wanted = if format.is_some() { 2 } else { 4 };
            while good < wanted {
                let h = match at.checked_sub(pos).map(|p| p as usize) {
                    Some(p) if p + HEAD <= size => b[p..p + HEAD].to_vec(),
                    _ if at + HEAD as u64 > end => {
                        // Accept a match which runs up to the end.
                        if at == end && good > 0 {
                            good = wanted
                        }
                        break;
                    }
                    _ => read(f, at, HEAD)?,
                };
                let len = match fmt {
                    Some(v) => v.len(&h),
                    None => Format::of(&h).map(|(v, n)| {
                        fmt = Some(v);
                        n
                    }),
                }
                .or_else(|| {
                    let v = fmt?;
                    ac3::extension_size(&h, (h[2] as usize >> 3) & 7, v.rate, v.unit)
                });
                let Some(len) = len else {
                    break;
                };
                at += len as u64;
                good += 1;
            }
            if good >= wanted {
                return Some(pos + i as u64);
            }
        }
        pos += (size - HEAD) as u64;
    }
    None
}
// Layer III without a bitrate: the distance to the next header is constant.
fn free_format<R: Read + Seek>(
    f: &mut BufReader<R>,
    pos: u64,
    end: u64,
) -> Option<(Format, usize)> {
    let b = read(f, pos, (end - pos).min(8192) as usize)?;
    let (rate, pad) = mp3::free(&b)?;
    for i in 24..b.len().saturating_sub(HEAD) {
        if b[i] != 0xff || mp3::free(&b[i..]).is_none_or(|v| v.0 != rate) {
            continue;
        }
        let format = Format {
            kind: Kind::Mp3,
            rate,
            unit: if rate >= 32000 { 1152 } else { 576 },
            free: i.checked_sub(pad)?,
        };
        let next = i + format.len(&b[i..])?;
        if b.get(next..next + HEAD)
            .is_none_or(|h| format.len(h).is_some())
        {
            return Some((format, i));
        }
    }
    None
}
/// Known containers are never searched for loose packets.
pub(super) fn searchable(h: &[u8]) -> bool {
    !(h.starts_with(&[0, 0, 1])
        || h.starts_with(&[0, 0, 0, 1])
        || [
            &b"RIFF"[..],
            b"OggS",
            b"\x1a\x45\xdf\xa3",
            b"FLV",
            b"\x30\x26\xb2\x75",
            b"\x89PNG",
            b"GIF8",
            b"BM",
            b"\xff\xd8\xff",
        ]
        .iter()
        .any(|m| h.starts_with(m))
        || h.get(4..8).is_some_and(|k| {
            matches!(
                k,
                b"ftyp" | b"moov" | b"mdat" | b"free" | b"wide" | b"skip" | b"moof" | b"styp"
            )
        })
        || h.first() == Some(&0x47) && h.get(188) == Some(&0x47))
}
/// Decode a whole file held in memory.
pub(super) fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
    let mut r = BufReader::new(std::io::Cursor::new(b));
    let mut s = Compressed::index(&mut r, 0, b.len() as u64, None)?;
    if s.count() > LIMIT / 8 {
        return None;
    }
    let mut all = crate::Pcm::with_capacity(s.count());
    while all.len() < s.count() {
        s.load(&mut r, m, all.len())?;
        all.append(&mut m.samples);
    }
    m.samples = all;
    m.origin = 0;
    Some(())
}

#[test]
fn packet_anchors_follow_metadata_and_resynchronized_frames() {
    let mut bytes = b"ID3\x04\0\0\0\0\0\0".to_vec();
    let mut frame = vec![255, 0xfb, 0x90, 0xc0];
    let stride = mp3::header(&frame).unwrap().1;
    frame.resize(stride, 0);
    bytes.extend(frame.repeat(256));
    bytes.extend([1, 2]);
    bytes.extend(frame.repeat(2));
    let mut input = BufReader::new(std::io::Cursor::new(&bytes));
    let index = Compressed::index(&mut input, 0, bytes.len() as u64, None).unwrap();
    assert_eq!(index.anchors, [10, 12 + 256 * stride as u64]);
    assert_eq!(index.specs(), (44100, 258 * 1152));
}

#[test]
fn ape_tag_requires_flag_byte_and_forward_progress() {
    let mut h = [0; 32];
    h[..8].copy_from_slice(b"APETAGEX");
    for n in 0..=32 {
        assert_eq!(tag(&mut std::io::Cursor::new(&h), 0, n), None);
    }
    h[23] = 32;
    assert_eq!(tag(&mut std::io::Cursor::new(&h), 0, 32), Some(32));
    h[12] = 16;
    assert_eq!(tag(&mut std::io::Cursor::new(&h), 0, 32), Some(48));
}
