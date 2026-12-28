// Microsoft ASF 01.20.05 sections 3, 5.2 and 9.
// Map selected payloads to the existing seekable elementary stream.
use super::*;
const HEADER: [u8; 16] = [
    0x30, 0x26, 0xb2, 0x75, 0x8e, 0x66, 0xcf, 0x11, 0xa6, 0xd9, 0, 0xaa, 0, 0x62, 0xce, 0x6c,
];
const FILE: [u8; 16] = [
    0xa1, 0xdc, 0xab, 0x8c, 0x47, 0xa9, 0xcf, 0x11, 0x8e, 0xe4, 0, 0xc0, 0x0c, 0x20, 0x53, 0x65,
];
const STREAM: [u8; 16] = [
    0x91, 7, 0xdc, 0xb7, 0xb7, 0xa9, 0xcf, 0x11, 0x8e, 0xe6, 0, 0xc0, 0x0c, 0x20, 0x53, 0x65,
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
    id: usize,
    track: Track,
    fmt: Vec<u8>,
    remaining: usize,
    size: usize,
}
impl Parser {
    fn add(&mut self, offset: u64, len: usize) -> Option<()> {
        if len == 0 || self.track.entries.len() >= 4_000_000 {
            return None;
        }
        self.track.entries.push((self.track.length, offset, 0));
        self.track.length += len as u64;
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
            let stream = number(&mut b, 1)? & 127;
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
            if stream != self.id {
                continue;
            }
            if n == 1 {
                if self.remaining != 0 {
                    return None;
                }
                while !payload.is_empty() {
                    let count = number(&mut payload, 1)?;
                    let start = pos + (len - payload.len()) as u64;
                    take(&mut payload, count)?;
                    self.add(start, count)?;
                }
            } else {
                if n >= 8 {
                    let size = le(rep, 0)?;
                    if self.remaining == 0 {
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
                self.remaining = self.remaining.checked_sub(len)?;
                self.add(pos, len)?;
            }
        }
        b.is_empty().then_some(())
    }
    fn parse(mut r: impl Read) -> Option<Self> {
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
            } else if obj[..16] == STREAM && obj.get(24..40)? == AUDIO && sel.is_none() {
                let id = short(obj, 72)?;
                if id & 0x8000 != 0 || id & 127 == 0 {
                    continue;
                }
                let fmt = obj.get(78..78 + le(obj, 64)?)?;
                let correction = obj.get(78 + fmt.len()..78 + fmt.len() + le(obj, 68)?)?;
                if correction.first().is_some_and(|v| *v > 1) {
                    continue;
                }
                if matches!(
                    short(fmt, 0)?,
                    1 | 3 | 6 | 7 | 0x50 | 0x55 | 0x2000 | 0x160 | 0x161
                ) {
                    sel = Some((id & 127, fmt.to_vec()))
                }
            }
        }
        let (id, fmt) = sel?;
        let mut p = Self {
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
}
pub(crate) struct Reader {
    input: BufReader<Elementary>,
    audio: Audio,
}
impl Reader {
    pub(crate) fn open(path: &Path, r: impl Read) -> Option<(Self, u64)> {
        let p = Parser::parse(r)?;
        let end = p.track.length;
        let mut input = BufReader::new(Elementary::open(path, p.track, 0)?);
        let (audio, count) = match short(&p.fmt, 0)? {
            0x160 | 0x161 => {
                let t = wma::Track::new(&p.fmt, end)?;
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
        Some((Self { input, audio }, count))
    }
    pub(crate) fn load(&mut self, m: &mut Media, n: usize) -> Option<()> {
        match &mut self.audio {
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
pub(crate) fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
    let p = Parser::parse(b)?;
    let mut audio = Vec::new();
    for (i, &(start, physical, _)) in p.track.entries.iter().enumerate() {
        let end = p.track.entries.get(i + 1).map_or(p.track.length, |e| e.0);
        audio.extend_from_slice(b.get(physical as usize..(physical + (end - start)) as usize)?);
    }
    match short(&p.fmt, 0)? {
        0x50 => mp2::decode(m, &audio),
        0x55 => mp3::decode(m, &audio),
        0x2000 => ac3::decode(m, &audio),
        _ => m.wave(&p.fmt, &audio),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parser() -> Parser {
        Parser {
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
