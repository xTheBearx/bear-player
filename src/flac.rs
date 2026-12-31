// RFC 9639. Frames are located by their checked headers, so seeking works
// without a table and playback resumes after damaged or missing data.
use super::{LIMIT, Media, Pcm, be, mix};
use std::io::{Read, Seek, SeekFrom};
#[derive(Clone)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    pub pos: usize,
}
impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    // At least 57 valid bits, zero-filled beyond the end.
    pub fn peek(&self) -> u64 {
        let i = self.pos / 8;
        let word = match self.data.get(i..i + 8) {
            Some(b) => u64::from_be_bytes(b.try_into().unwrap()),
            None => {
                let mut b = [0; 8];
                let rest = self.data.get(i..).unwrap_or_default();
                b[..rest.len()].copy_from_slice(rest);
                u64::from_be_bytes(b)
            }
        };
        word << (self.pos % 8)
    }
    pub fn skip(&mut self, n: usize) -> Option<()> {
        self.pos += n;
        (self.pos <= self.data.len() * 8).then_some(())
    }
    pub fn read(&mut self, n: usize) -> Option<usize> {
        if n == 0 {
            return Some(0);
        }
        let v = self.peek() >> (64 - n);
        self.skip(n)?;
        Some(v as usize)
    }
    pub fn signed(&mut self, n: usize) -> Option<i64> {
        if n == 0 {
            return Some(0);
        }
        let v = self.peek() as i64 >> (64 - n);
        self.skip(n)?;
        Some(v)
    }
    pub fn unary(&mut self) -> Option<usize> {
        let mut n = 0;
        loop {
            let z = self.peek().leading_zeros().min(56) as usize;
            n += z;
            if z < 56 {
                self.skip(z + 1)?;
                return Some(n);
            }
            self.skip(z)?;
        }
    }
    fn frame_number(&mut self) -> Option<u64> {
        let first = self.read(8)?;
        let n = (first as u8).leading_ones() as usize;
        if n == 1 || n == 8 {
            return None;
        }
        let mut number = (first & (0x7f >> n)) as u64;
        for _ in 1..n {
            let v = self.read(8)?;
            if v >> 6 != 2 {
                return None;
            }
            number = number << 6 | (v & 63) as u64
        }
        Some(number)
    }
    fn block_samples(&mut self, code: usize, rate: usize) -> Option<usize> {
        let count = match code {
            1 => 192,
            2..=5 => 576 << (code - 2),
            6 => self.read(8)? + 1,
            7 => self.read(16)? + 1,
            _ => 256 << (code - 8),
        };
        self.read(match rate {
            12 => 8,
            13 | 14 => 16,
            _ => 0,
        })?;
        Some(count)
    }
    fn subframe(&mut self, count: usize, width: usize) -> Option<Vec<i64>> {
        if self.read(1)? != 0 {
            return None;
        }
        let mode = self.read(6)?;
        let waste = if self.read(1)? == 1 {
            1 + self.unary()?
        } else {
            0
        };
        if waste >= width {
            return None;
        }
        let w = width - waste;
        let mut v = Vec::with_capacity(count);
        match mode {
            0 => v.resize(count, self.signed(w)?),
            1 => {
                for _ in 0..count {
                    v.push(self.signed(w)?)
                }
            }
            8..=12 | 32..=63 => {
                let order = if mode < 32 { mode - 8 } else { mode - 31 };
                if order > count {
                    return None;
                }
                for _ in 0..order {
                    v.push(self.signed(w)?)
                }
                let mut coeff = [0i64; 32];
                let mut shift = 0;
                if mode < 32 {
                    const FIXED: [&[i64]; 5] = [&[], &[1], &[2, -1], &[3, -3, 1], &[4, -6, 4, -1]];
                    coeff[..order].copy_from_slice(FIXED[order]);
                } else {
                    let precision = self.read(4)? + 1;
                    shift = self.signed(5)?;
                    if precision > 15 || shift < 0 {
                        return None;
                    }
                    for c in &mut coeff[..order] {
                        *c = self.signed(precision)?
                    }
                }
                self.residual(&mut v, count, order)?;
                // Reversed so that both slices run forward in time.
                coeff[..order].reverse();
                let coeff = &coeff[..order];
                for i in order..count {
                    let sum: i64 = coeff
                        .iter()
                        .zip(&v[i - order..i])
                        .fold(0, |s, (a, b)| s.wrapping_add(a.wrapping_mul(*b)));
                    v[i] = v[i].wrapping_add(sum >> shift);
                }
            }
            _ => return None,
        }
        if waste > 0 {
            for x in &mut v {
                *x <<= waste
            }
        }
        Some(v)
    }
    fn residual(&mut self, v: &mut Vec<i64>, count: usize, order: usize) -> Option<()> {
        let k = self.read(2)? + 4;
        if k > 5 {
            return None;
        }
        let parts = 1 << self.read(4)?;
        let size = count / parts;
        if !count.is_multiple_of(parts) || size < order {
            return None;
        }
        for p in 1..=parts {
            let rice = self.read(k)?;
            let left = p * size - v.len();
            if rice == (1 << k) - 1 {
                let n = self.read(5)?;
                for _ in 0..left {
                    v.push(self.signed(n)?)
                }
                continue;
            }
            for _ in 0..left {
                let word = self.peek();
                let z = word.leading_zeros() as usize;
                // Quotient and remainder usually fit one word.
                let u = if z + 1 + rice <= 56 {
                    self.skip(z + 1 + rice)?;
                    let low = (word << (z + 1)) >> 1 >> (63 - rice);
                    (z as u64) << rice | low
                } else {
                    (self.unary()? as u64) << rice | self.read(rice)? as u64
                };
                v.push((u >> 1) as i64 ^ -((u & 1) as i64));
            }
        }
        Some(())
    }
}
fn crc8(b: &[u8]) -> u8 {
    b.iter().fold(0u8, |c, &v| {
        (0..8).fold(c ^ v, |c, _| (c << 1) ^ if c >= 128 { 7 } else { 0 })
    })
}
static CRC: std::sync::LazyLock<[u16; 256]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|i| {
        (0..8).fold((i as u16) << 8, |c, _| {
            (c << 1) ^ if c >= 32768 { 0x8005 } else { 0 }
        })
    })
});
/// Properties shared by all frames, from the STREAMINFO block.
#[derive(Clone)]
pub(super) struct Info {
    pub rate: usize,
    channels: usize,
    depth: usize,
    block: usize,
    total: u64,
    weights: Vec<mix::Gains>,
}
struct Header {
    len: usize,
    /// Position of the first sample.
    start: u64,
    count: usize,
    mode: usize,
    bits: usize,
}
impl Info {
    /// `blocks` follows the STREAMINFO header: its body, then other blocks.
    pub fn new(info: &[u8]) -> Option<Self> {
        let meta = u64::from_be_bytes(info.get(10..18)?.try_into().ok()?);
        let channels = (meta >> 41 & 7) as usize + 1;
        let order: &[mix::Speaker] = match channels {
            3 => &[mix::FL, mix::FR, mix::FC],
            4 => &[mix::FL, mix::FR, mix::BL, mix::BR],
            n => mix::wave_order(n),
        };
        let i = Self {
            rate: (meta >> 44) as usize,
            channels,
            depth: (meta >> 36 & 31) as usize + 1,
            block: be(info, 0)? >> 16,
            total: meta & 0xfffffffff,
            weights: mix::weights(order),
        };
        (i.rate > 0 && i.depth >= 4).then_some(i)
    }
    /// A speaker mask stored in the Vorbis comments overrides the order.
    fn comment(&mut self, b: &[u8]) {
        let text = b"WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x";
        if let Some(i) = b
            .windows(text.len())
            .position(|w| w.eq_ignore_ascii_case(text))
        {
            let digits = &b[i + text.len()..];
            let n = digits.iter().take_while(|c| c.is_ascii_hexdigit()).count();
            if let Some(mask) = std::str::from_utf8(&digits[..n.min(8)])
                .ok()
                .and_then(|s| usize::from_str_radix(s, 16).ok())
                && mask != 0
            {
                self.weights = mix::weights(&mix::mask_order(mask, self.channels));
            }
        }
    }
    fn header(&self, data: &[u8]) -> Option<Header> {
        let b = data.get(..data.len().min(16))?;
        if *b.first()? != 0xff || b.get(1)? & 0xfe != 0xf8 {
            return None;
        }
        let mut r = Bits { data: b, pos: 16 };
        let (code, rate, mode) = (r.read(4)?, r.read(4)?, r.read(4)?);
        let bits = [self.depth, 8, 12, 0, 16, 20, 24, 32][r.read(3)?];
        if code == 0
            || rate == 15
            || mode > 10
            || (if mode < 8 { mode + 1 } else { 2 }) != self.channels
            || bits == 0
            || r.read(1)? != 0
        {
            return None;
        }
        let number = r.frame_number()?;
        let count = r.block_samples(code, rate)?;
        let len = r.pos / 8;
        if crc8(&b[..len]) != *b.get(len)? {
            return None;
        }
        Some(Header {
            len: len + 1,
            start: if b[1] & 1 != 0 {
                number
            } else {
                number * if self.block == 0 { count } else { self.block } as u64
            },
            count,
            mode,
            bits,
        })
    }
    /// Decode one frame and return its length in bytes.
    pub fn frame(&self, data: &[u8], out: &mut Pcm) -> Option<usize> {
        let h = self.header(data)?;
        if out.len() + h.count > LIMIT / 8 {
            return None;
        }
        let mut r = Bits {
            data,
            pos: h.len * 8,
        };
        let mut ch = Vec::with_capacity(self.channels);
        for c in 0..self.channels {
            let side = matches!((h.mode, c), (8 | 10, 1) | (9, 0));
            ch.push(r.subframe(h.count, h.bits + usize::from(side))?);
        }
        let end = r.pos.div_ceil(8) + 2;
        let crc = data
            .get(..end)?
            .iter()
            .fold(0u16, |c, &v| c << 8 ^ CRC[((c >> 8) as u8 ^ v) as usize]);
        if crc != 0 {
            return None;
        }
        let scale = 1. / (1u64 << (h.bits - 1)) as f32;
        match &ch[..] {
            [a] => out.extend(a.iter().map(|&x| [x as f32 * scale; 2])),
            [a, b] => out.extend(a.iter().zip(b).map(|(&x, &y)| {
                let (l, r) = match h.mode {
                    8 => (x, x.wrapping_sub(y)),
                    9 => (x.wrapping_add(y), y),
                    10 => {
                        let right = x.wrapping_sub(y >> 1);
                        (right.wrapping_add(y), right)
                    }
                    _ => (x, y),
                };
                [l as f32 * scale, r as f32 * scale]
            })),
            _ => {
                let mut all = vec![mix::Gains::default(); h.count];
                for (c, w) in ch.iter().zip(&self.weights) {
                    for (o, &v) in all.iter_mut().zip(c) {
                        let v = v as f32 * scale;
                        for (o, w) in o.iter_mut().zip(w) {
                            *o += v * w
                        }
                    }
                }
                out.add(mix::wide(&self.weights), all)
            }
        }
        Some(end)
    }
    /// Offset of the next plausible frame at or after `from`.
    fn find(&self, data: &[u8], from: usize) -> Option<(usize, Header)> {
        (from..data.len().saturating_sub(5)).find_map(|i| {
            if data[i] != 0xff || data[i + 1] & 0xfe != 0xf8 {
                return None;
            }
            Some((i, self.header(&data[i..])?))
        })
    }
}
pub(super) fn decode(m: &mut Media, b: &[u8]) -> Option<()> {
    let s = Stream::open(&mut std::io::Cursor::new(b))?;
    if s.count > (LIMIT / 8) as u64 {
        return None;
    }
    m.rate = s.info.rate as u32;
    let mut pos = s.first as usize;
    while pos < b.len() {
        match s.info.frame(b.get(pos..)?, &mut m.samples) {
            Some(n) => pos += n,
            // Only tags or an incomplete frame may follow the music.
            None if m.samples.len() as u64 >= s.count => break,
            None => return None,
        }
    }
    m.samples.truncate(s.count as usize);
    Some(())
}
/// Write the stream description that a frame repeats in its own header.
pub(super) fn describe(b: &[u8]) -> Option<Vec<u8>> {
    let v = *b.get(3)? as usize;
    let mode = v >> 4;
    let channels = if mode < 8 { mode + 1 } else { 2 };
    let depth = [0, 8, 12, 0, 16, 20, 24, 32][v >> 1 & 7];
    let rate = [
        0, 88200, 176400, 192000, 8000, 16000, 22050, 24000, 32000, 44100, 48000, 96000,
    ];
    let rate = *rate.get((b[2] & 15) as usize).filter(|&&v| v > 0)?;
    if depth == 0 {
        return None;
    }
    let mut info = vec![0; 34];
    let meta = (rate as u64) << 44 | (channels as u64 - 1) << 41 | (depth as u64 - 1) << 36;
    info[10..18].copy_from_slice(&meta.to_be_bytes());
    let size = Info::new(&info)?.header(b)?.count as u16;
    info[..2].copy_from_slice(&size.to_be_bytes());
    info[2..4].copy_from_slice(&size.to_be_bytes());
    Some(info)
}
// Ogg FLAC mapping: unwrap one logical stream, retaining native metadata.
pub(super) fn ogg(m: &mut Media, mut b: &[u8]) -> Option<()> {
    let mut serial = None;
    let mut links: Vec<Vec<u8>> = vec![];
    while let Some(count) = b.get(26) {
        if !b.starts_with(b"OggS\0") {
            break;
        }
        let offset = 27 + *count as usize;
        let size: usize = b.get(27..offset)?.iter().map(|&v| v as usize).sum();
        let Some(body) = b.get(offset..offset + size) else {
            break;
        };
        if serial.is_none() && body.starts_with(b"\x7fFLAC\x01") {
            serial = Some(super::le(b, 14)?);
            links.push(vec![]);
        }
        if serial == super::le(b, 14) {
            links.last_mut()?.extend_from_slice(body);
            if b[5] & 4 != 0 {
                serial = None
            }
        }
        b = &b[offset + size..]
    }
    // Chained streams continue the first one at the same rate.
    let mut samples = Pcm::default();
    for (i, link) in links.iter().enumerate() {
        let rate = m.rate;
        let ok = decode(m, link.get(9..)?).is_some() && (i == 0 || rate == m.rate);
        if !ok {
            m.rate = rate;
            break;
        }
        samples.append(&mut m.samples);
    }
    m.samples = samples;
    (!m.samples.is_empty()).then_some(())
}

pub(super) struct Stream {
    pub info: Info,
    first: u64,
    end: u64,
    pub count: u64,
    /// Next frame of a sequential read.
    pos: u64,
    sample: u64,
}
fn read<R: Read + Seek>(r: &mut R, pos: u64, end: u64, n: u64) -> Option<Vec<u8>> {
    r.seek(SeekFrom::Start(pos)).ok()?;
    let mut b = vec![0; n.min(end.checked_sub(pos)?) as usize];
    r.read_exact(&mut b).ok()?;
    Some(b)
}
const LONGEST: u64 = 1 << 21;
impl Stream {
    pub fn open<R: Read + Seek>(r: &mut R) -> Option<Self> {
        let end = r.seek(SeekFrom::End(0)).ok()?;
        let head = read(r, 0, end, 10)?;
        let mut pos = super::mp3::offset(&head)? as u64;
        if read(r, pos, end, 4)? != b"fLaC" {
            return None;
        }
        pos += 4;
        let mut info: Option<Info> = None;
        loop {
            let key = be(&read(r, pos, end, 4)?, 0)?;
            let n = (key & 0xffffff) as u64;
            match key >> 24 & 127 {
                0 => info = Some(Info::new(&read(r, pos + 4, end, n)?)?),
                4 if n <= 1 << 20 => {
                    if let Some(i) = &mut info {
                        i.comment(&read(r, pos + 4, end, n)?)
                    }
                }
                _ => (),
            }
            pos += 4 + n;
            if key >> 31 != 0 {
                break;
            }
        }
        let mut s = Self {
            info: info?,
            first: pos,
            end,
            count: 0,
            pos,
            sample: 0,
        };
        s.count = s.length(r)?;
        (s.count > 0).then_some(s)
    }
    // The last complete frame decides, because the header may lack a length
    // and the file may be incomplete.
    fn length<R: Read + Seek>(&self, r: &mut R) -> Option<u64> {
        let mut scratch = Pcm::default();
        for size in [1 << 16, LONGEST] {
            let from = self.end.saturating_sub(size).max(self.first);
            let data = read(r, from, self.end, size)?;
            let mut at = data.len();
            while let Some(i) = data[..at].iter().rposition(|&b| b == 0xff) {
                at = i;
                if let Some(h) = self.info.header(&data[i..])
                    && self.info.frame(&data[i..], &mut scratch).is_some()
                {
                    let n = h.start + h.count as u64;
                    return Some(if self.info.total == 0 {
                        n
                    } else {
                        n.min(self.info.total)
                    });
                }
                scratch.clear();
            }
            if from == self.first {
                break;
            }
        }
        // Keep a large picture or unknown tag at the end from hiding it.
        (self.info.total > 0).then_some(self.info.total)
    }
    // Bisect the file for the frame holding sample `n`.
    fn seek<R: Read + Seek>(&mut self, r: &mut R, n: u64) -> Option<()> {
        let (mut lo, mut hi) = (self.first, self.end);
        self.sample = 0;
        self.pos = lo;
        while hi - lo > 1 << 16 {
            crate::index::active()?;
            let mid = lo + (hi - lo) / 2;
            let mut size = 1 << 16;
            let found = loop {
                let data = read(r, mid, hi, size)?;
                let hit = self.info.find(&data, 0).filter(|(_, h)| {
                    h.start >= self.sample && h.start < self.count.max(self.sample + 1)
                });
                if hit.is_some() || size >= LONGEST || mid + size >= hi {
                    break hit;
                }
                size *= 4;
            };
            match found {
                Some((i, h)) if h.start <= n => {
                    lo = mid + i as u64;
                    self.pos = lo;
                    self.sample = h.start;
                    if h.start + h.count as u64 > n {
                        break;
                    }
                }
                _ => hi = mid,
            }
        }
        Some(())
    }
    pub fn load<R: Read + Seek>(&mut self, r: &mut R, m: &mut Media, n: usize) -> Option<()> {
        let n = n as u64;
        m.rate = self.info.rate as u32;
        if n < self.sample || n - self.sample > 1 << 17 {
            self.seek(r, n)?
        }
        let mut size = 1 << 16;
        loop {
            crate::index::active()?;
            m.samples.clear();
            let data = read(r, self.pos, self.end, size)?;
            let Some(used) = self.info.frame(&data, &mut m.samples) else {
                if self.pos + size < self.end && size < LONGEST {
                    size *= 4;
                    continue;
                }
                m.samples.clear();
                // Replace what is missing up to the next good frame.
                let next = self.info.find(&data, 1).filter(|v| v.1.start > self.sample);
                if !m.recovery || self.sample >= self.count {
                    return None;
                }
                m.recovered += 1;
                let (skip, until) = match next {
                    Some((i, h)) => (i as u64, h.start.min(self.count)),
                    None => (data.len() as u64, self.count),
                };
                self.pos += skip;
                if n < until {
                    let gap = (until - self.sample).min(1 << 16);
                    let from = if n < self.sample + gap {
                        self.sample
                    } else {
                        n
                    };
                    m.origin = from as usize;
                    m.samples.resize((until - from).min(1 << 16) as usize);
                    self.sample = until;
                    return Some(());
                }
                self.sample = until;
                continue;
            };
            m.origin = self.sample as usize;
            self.pos += used as u64;
            self.sample += m.samples.len() as u64;
            if n < self.sample || self.sample >= self.count {
                m.samples
                    .truncate(self.count.saturating_sub(m.origin as u64) as usize);
                return (!m.samples.is_empty()).then_some(());
            }
            size = 1 << 16;
        }
    }
}
#[test]
fn frame_headers() {
    let mut info = [0; 34];
    info[..4].copy_from_slice(&[16, 0, 16, 0]);
    // 44.1 kHz, two channels, 16 bits.
    info[10..18].copy_from_slice(&[0x0a, 0xc4, 0x42, 0xf0, 0, 0, 0, 0]);
    let info = Info::new(&info).unwrap();
    assert_eq!((info.rate, info.channels, info.depth), (44100, 2, 16));
    let mut h = vec![0xff, 0xf8, 0xc9, 0x18, 0xc2, 0x80];
    h.push(crc8(&h));
    let v = info.header(&h).unwrap();
    assert_eq!((v.start, v.count, v.len), (128 * 4096, 4096, 7));
    h[4] ^= 1;
    assert!(info.header(&h).is_none());
    let mut b = Bits {
        data: &[0, 0, 0, 0, 0, 0, 0, 0, 0, 16, 1],
        pos: 0,
    };
    assert_eq!(b.unary(), Some(75));
    assert_eq!(b.unary(), Some(11));
    assert_eq!(b.unary(), None);
}

#[test]
fn explicit_block_and_rate_follow_variable_sample_address() {
    let mut info = [0; 34];
    info[..4].copy_from_slice(&[16, 0, 16, 0]);
    info[10..18].copy_from_slice(&[0x0a, 0xc4, 0x42, 0xf0, 0, 0, 0, 0]);
    let info = Info::new(&info).unwrap();
    let mut bytes = vec![0xff, 0xf9, 0x7d, 0xa8, 0xe0, 0xa0, 0x80, 0, 63, 0xac, 0x44];
    bytes.push(crc8(&bytes));
    let h = info.header(&bytes).unwrap();
    assert_eq!((h.start, h.count, h.mode, h.bits), (2048, 64, 10, 16));
    for n in 0..bytes.len() {
        assert!(info.header(&bytes[..n]).is_none());
    }
    bytes[5] = 0;
    bytes.pop();
    bytes.push(crc8(&bytes));
    assert!(info.header(&bytes).is_none());
}
