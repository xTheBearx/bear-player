// Random access for fixed-stride streams. Keep time in absolute sample/frame
// numbers so a seek never depends on the previously decoded window.
use super::*;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
};
enum Layout {
    Wmv(Box<transport::asf::Video>),
    Asf(Box<transport::asf::Reader>),
    Mpeg(Box<mpeg::Indexed>),
    Flac(Flac),
    Audio(Box<Compressed>),
    Wave(Vec<u8>),
    Wma(wma::Track),
    Pro(wmapro::Track),
    Voice(Box<wmavoice::Track>),
    Au(Vec<u8>),
    Y4(Vec<u8>),
}
pub(super) struct Stream {
    file: BufReader<File>,
    layout: Layout,
    base: u64,
    stride: usize,
    count: usize,
}
fn read<R: Read + Seek>(f: &mut R, pos: u64, n: usize) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(pos)).ok()?;
    let mut b = vec![0; n];
    f.read_exact(&mut b).ok()?;
    Some(b)
}
impl Stream {
    fn probe(path: &Path) -> Option<Self> {
        let mut file = BufReader::new(File::open(path).ok()?);
        let end = file.get_ref().metadata().ok()?.len();
        let h = read(&mut file, 0, 24)?;
        let (layout, base, stride, len) = match &h[..4] {
            _ if h.starts_with(b"ID3")
                || aac::header(&h).is_some()
                || mp3::header(&h).is_some()
                || ac3::header(&h).is_some()
                || mp2::header(&h).is_some() =>
            {
                let p = mp3::offset(&h)? as u64;
                let c = Compressed::index(&mut file, p, end, index::Cache::for_file(path))?;
                let count = c.frames * c.unit;
                (Layout::Audio(Box::new(c)), 0, 1, count as u64)
            }
            [0x30, 0x26, 0xb2, 0x75] => {
                file.rewind().ok()?;
                if let Some((v, n)) = transport::asf::Video::open(path, &mut file) {
                    (Layout::Wmv(Box::new(v)), 0, 1, n)
                } else {
                    file.rewind().ok()?;
                    let (a, n) = transport::asf::Reader::open(path, &mut file)?;
                    (Layout::Asf(Box::new(a)), 0, 1, n)
                }
            }
            [0, 0, 1, 179] => {
                let c = mpeg::Indexed::scan(&mut file)?;
                let n = c.count();
                (Layout::Mpeg(Box::new(c)), 0, 1, n as u64)
            }
            b"fLaC" => {
                let info = read(&mut file, 8, 34)?;
                let count =
                    (u64::from_be_bytes(info[10..18].try_into().ok()?) & 0xfffffffff) as usize;
                let mut pos = 4;
                loop {
                    let key = be(&read(&mut file, pos, 4)?, 0)?;
                    pos += 4 + (key & 0xffffff) as u64;
                    if key >> 31 != 0 {
                        break;
                    }
                }
                if pos >= end || be(&h, 4)? & 0x7fffffff != 34 {
                    return None;
                }
                let cache = index::Cache::for_file(path);
                let anchors = cache
                    .as_ref()
                    .and_then(|c| c.read())
                    .and_then(|words| {
                        if words.len() % 2 != 0 {
                            return None;
                        }
                        let a = words
                            .chunks_exact(2)
                            .map(|p| (p[0] as usize, p[1]))
                            .collect::<Vec<_>>();
                        (a.first() == Some(&(0, pos))
                            && a.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1)
                            && a.last()?.0 < count
                            && a.last()?.1 < end)
                            .then_some(a)
                    })
                    .unwrap_or_else(|| vec![(0, pos)]);
                (
                    Layout::Flac(Flac {
                        cache,
                        saved: anchors.len(),
                        info,
                        anchors,
                        end,
                    }),
                    0,
                    1,
                    count as u64,
                )
            }
            b"RIFF" | b"RF64" | b"BW64" if &h[8..12] == b"WAVE" => {
                let mut p = 12;
                let mut fmt = None;
                let mut data64 = None;
                loop {
                    let chunk = read(&mut file, p, 8)?;
                    let n = le(&chunk, 4)?;
                    p += 8;
                    match &chunk[..4] {
                        b"ds64" if n >= 28 && &h[..4] != b"RIFF" => {
                            data64 = Some(u64::from_le_bytes(
                                read(&mut file, p + 8, 8)?.try_into().ok()?,
                            ))
                        }
                        b"fmt " if n <= 4096 => fmt = Some(read(&mut file, p, n)?),
                        b"data" => {
                            let fmt = fmt?;
                            let fmt = if short(&fmt, 0)? == 0xfffe {
                                wave_format(&fmt)?.into_owned()
                            } else {
                                fmt
                            };
                            if matches!(short(&fmt, 0)?, 10 | 0x160..=0x163) {
                                let bytes = if n == u32::MAX as usize {
                                    data64?
                                } else {
                                    n as u64
                                };
                                if p.checked_add(bytes)? > end {
                                    return None;
                                }
                                if short(&fmt, 0)? == 10 {
                                    let t = wmavoice::Track::new(&fmt, bytes, &mut file, p)?;
                                    let count = t.count();
                                    break (Layout::Voice(Box::new(t)), p, 1, count as u64);
                                }
                                if matches!(short(&fmt, 0)?, 0x162 | 0x163) {
                                    let t = wmapro::Track::new(&fmt, bytes, &mut file, p)?;
                                    let count = t.count();
                                    break (Layout::Pro(t), p, 1, count as u64);
                                }
                                let track = wma::Track::new(&fmt, bytes, &mut file, p)?;
                                let count = track.count();
                                break (Layout::Wma(track), p, 1, count as u64);
                            }
                            let stride = short(&fmt, 12)?;
                            if stride != short(&fmt, 2)? * short(&fmt, 14)? / 8 {
                                return None;
                            }
                            break (
                                Layout::Wave(fmt),
                                p,
                                stride,
                                if n == u32::MAX as usize {
                                    data64.unwrap_or(end.checked_sub(p)?)
                                } else {
                                    n as u64
                                },
                            );
                        }
                        _ => (),
                    }
                    p += (n + n % 2) as u64;
                }
            }
            b".snd" => {
                let p = be(&h, 4)? as u64;
                let n = be(&h, 8)?;
                let bytes = match be(&h, 12)? {
                    1 | 2 | 27 => 1,
                    3 => 2,
                    4 => 3,
                    5 | 6 => 4,
                    7 => 8,
                    _ => return None,
                };
                let stride = bytes * be(&h, 20)?;
                (
                    Layout::Au(h),
                    p,
                    stride,
                    if n == 0xffffffff {
                        end.checked_sub(p)?
                    } else {
                        n as u64
                    },
                )
            }
            b"YUV4" => {
                file.rewind().ok()?;
                let mut header = vec![];
                file.by_ref().take(4096).read_until(10, &mut header).ok()?;
                let p = header.len() as u64;
                let fields = std::str::from_utf8(&header).ok()?.split_whitespace();
                let field = |key: char| fields.clone().find_map(|s| s.strip_prefix(key));
                let w = field('W')?.parse::<usize>().ok()?;
                let h = field('H')?.parse::<usize>().ok()?;
                if w > 8192 || h > 8192 {
                    return None;
                }
                let chroma = match field('C').unwrap_or("420") {
                    "mono" => 0,
                    "444" => w * h,
                    "422" => w.div_ceil(2) * h,
                    "420" | "420jpeg" | "420mpeg2" | "420paldv" => w.div_ceil(2) * h.div_ceil(2),
                    _ => return None,
                };
                (
                    Layout::Y4(header),
                    p,
                    6 + w * h + 2 * chroma,
                    end.checked_sub(p)?,
                )
            }
            _ => return None,
        };
        if stride == 0
            || len == 0
            || (!matches!(
                layout,
                Layout::Audio(_)
                    | Layout::Flac(_)
                    | Layout::Asf(_)
                    | Layout::Wmv(_)
                    | Layout::Pro(_)
                    | Layout::Voice(_)
                    | Layout::Wma(_)
            ) && base.checked_add(len)? > end)
            || len % stride as u64 != 0
        {
            return None;
        }
        Some(Self {
            file,
            layout,
            base,
            stride,
            count: (len / stride as u64) as usize,
        })
    }
    fn fill(&mut self, m: &mut Media, n: usize) -> Option<()> {
        let n = n.min(self.count - 1);
        if let Layout::Voice(t) = &mut self.layout {
            return t.load(m, n);
        }
        if let Layout::Pro(t) = &self.layout {
            return t.load(&mut self.file, self.base, m, n);
        }
        if let Layout::Wma(t) = &mut self.layout {
            return t.load(&mut self.file, self.base, m, n);
        }
        if let Layout::Wmv(v) = &mut self.layout {
            return v.load(m, n);
        }
        if let Layout::Asf(a) = &mut self.layout {
            return a.load(m, n);
        }
        if let Layout::Mpeg(c) = &mut self.layout {
            c.load(&mut self.file, m, n)?;
            m.origin = n;
            return Some(());
        }
        if let Layout::Flac(c) = &mut self.layout {
            return c.load(&mut self.file, m, n);
        }
        if let Layout::Audio(c) = &mut self.layout {
            return c.load(&mut self.file, m, n);
        }
        let size = if matches!(self.layout, Layout::Y4(_)) {
            1
        } else {
            32768
        };
        let start = n / size * size;
        let bytes = read(
            &mut self.file,
            self.base + (start * self.stride) as u64,
            (self.count - start).min(size) * self.stride,
        )?;
        m.samples.clear();
        m.frames.clear();
        m.origin = start;
        match &self.layout {
            Layout::Mpeg(_)
            | Layout::Audio(_)
            | Layout::Flac(_)
            | Layout::Asf(_)
            | Layout::Wmv(_)
            | Layout::Pro(_)
            | Layout::Voice(_)
            | Layout::Wma(_) => unreachable!(),
            Layout::Wave(fmt) => m.wave(fmt, &bytes)?,
            Layout::Au(h) => {
                let mut data = h.clone();
                data[4..8].copy_from_slice(&24u32.to_be_bytes());
                data[8..12].copy_from_slice(&(bytes.len() as u32).to_be_bytes());
                data.extend(bytes);
                let a = Media::decode(&data)?;
                m.rate = a.rate;
                m.samples = a.samples
            }
            Layout::Y4(header) => {
                if !bytes.starts_with(b"FRAME\n") {
                    return None;
                }
                m.y4m(header)?;
                let format = std::str::from_utf8(header)
                    .ok()?
                    .split_ascii_whitespace()
                    .find_map(|f| f.strip_prefix('C'))
                    .unwrap_or("420");
                if m.yuv(&bytes[6..], format.as_bytes())? != bytes.len() - 6 {
                    return None;
                }
            }
        }
        Some(())
    }
}
impl Media {
    pub fn playback(path: &Path) -> Result<Self, String> {
        if let Some(mut s) = Stream::probe(path) {
            let mut m = Self::default();
            s.fill(&mut m, 0).ok_or("Invalid stream")?;
            m.stream = Some(s);
            return Ok(m);
        }
        if let Some(m) = transport::System::open(path) {
            return Ok(m);
        }
        if let Some(m) = movie::Movie::open(path, 0) {
            return Ok(m);
        }
        index::active().ok_or("Open cancelled")?;
        Self::open_whole(path)
    }
    pub fn fixed_video(&self) -> bool {
        self.stream
            .as_ref()
            .is_some_and(|s| matches!(s.layout, Layout::Y4(_)))
    }
    pub fn is_streaming(&self) -> bool {
        self.system.is_some() || self.stream.is_some() || self.movie.is_some()
    }
    pub fn origin(&self) -> usize {
        self.origin
    }
    pub fn prepare(&mut self, index: usize) -> Result<(), String> {
        if let Some(mut s) = self.system.take() {
            let ok = s.image(self, index);
            self.system = Some(s);
            return ok.ok_or("Invalid systems packet".into());
        }
        if self.movie.is_some() {
            if !self.frames.is_empty() {
                return self.movie_update(index, true);
            }
            return Ok(());
        }
        let loaded = self.samples.len().max(self.frames.len());
        if !self
            .stream
            .as_ref()
            .is_some_and(|s| matches!(s.layout, Layout::Wmv(_)))
            && index >= self.origin
            && index - self.origin < loaded
        {
            return Ok(());
        }
        if let Some(mut stream) = self.stream.take() {
            let ok = stream.fill(self, index);
            self.stream = Some(stream);
            ok.ok_or("Unable to read playback window")?;
        }
        Ok(())
    }
    pub fn sample(&mut self, index: usize) -> Result<[f32; 2], String> {
        if let Some(mut s) = self.system.take() {
            let need = index < self.origin || index - self.origin >= self.samples.len();
            let ok = !need || s.sound(self, index).is_some();
            self.system = Some(s);
            if !ok {
                return Err("Invalid systems audio".into());
            }
        } else if self.movie.is_some() {
            if index < self.origin || index - self.origin >= self.samples.len() {
                self.movie_update(index, false)?
            }
        } else if self
            .stream
            .as_ref()
            .is_some_and(|s| matches!(s.layout, Layout::Wmv(_)))
        {
            if index < self.origin || index - self.origin >= self.samples.len() {
                if let Some(mut stream) = self.stream.take() {
                    let ok = match &mut stream.layout {
                        Layout::Wmv(v) => v.sample(self, index),
                        _ => None,
                    };
                    self.stream = Some(stream);
                    ok.ok_or("Invalid ASF audio")?;
                }
            }
        } else {
            self.prepare(index)?;
        }
        Ok(self
            .samples
            .get(index.saturating_sub(self.origin))
            .copied()
            .unwrap_or_default())
    }
    pub(super) fn stream_duration(&self) -> Option<f64> {
        let s = self.stream.as_ref()?;
        if let Layout::Wmv(v) = &s.layout {
            return Some(v.duration(self));
        }
        Some(
            s.count as f64
                / if self.frames.is_empty() {
                    self.rate as f64
                } else {
                    self.fps
                },
        )
    }
}

// One checkpoint per 256 packets. Reconstruct transform overlap and the
// MPEG reservoir from preceding packets after a non-sequential seek.
pub(super) struct Compressed {
    end: u64,
    unit: usize,
    rate: usize,
    frames: usize,
    anchors: Vec<u64>,
    next: usize,
    pos: u64,
    mp: mp3::Decoder,
    layer2: [mp3::Bank; 2],
    dolby: Box<ac3::Decoder>,
    ad: aac::Decoder,
}
fn packet(h: &[u8]) -> Option<(usize, usize, usize)> {
    if let Some((rate, len)) = ac3::header(h) {
        Some((rate, len, ac3::unit(h)?))
    } else if let Some((rate, len, _)) = mp2::header(h) {
        Some((rate, len, 1152))
    } else if let Some((rate, len)) = mp3::header(h) {
        Some((rate, len, if rate >= 32000 { 1152 } else { 576 }))
    } else {
        let (i, _, _, len) = aac::header(h)?;
        Some((aac::RATES[i], len, 1024))
    }
}
fn packet_span<R: Read + Seek>(
    f: &mut BufReader<R>,
    pos: u64,
    end: u64,
    h: &[u8],
) -> Option<(usize, usize, usize)> {
    // The reader is immediately after the seven-byte header. Peek
    // within the existing buffer so indexing does not seek per frame.
    let (r, mut n, u) = packet(h)?;
    let mut skip = n.checked_sub(7)?;
    let mut id = 0;
    loop {
        if pos + n as u64 > end {
            return None;
        }
        f.seek_relative(skip as i64).ok()?;
        if ac3::header(h).is_none() || pos + n as u64 + 7 > end {
            break;
        }
        let mut next = [0; 7];
        f.read_exact(&mut next).ok()?;
        if !ac3::dependent(&next) {
            f.seek_relative(-7).ok()?;
            break;
        }
        let bytes = ac3::extension_size(&next, id, r, u)?;
        n += bytes;
        skip = bytes - 7;
        id += 1;
    }
    Some((r, n, u))
}
impl Compressed {
    pub(super) fn specs(&self) -> (usize, usize) {
        (self.rate, self.frames * self.unit)
    }
    pub(super) fn index<R: Read + Seek>(
        f: &mut BufReader<R>,
        base: u64,
        end: u64,
        cache: Option<index::Cache>,
    ) -> Option<Self> {
        let mut pos = base;
        let mut anchors = vec![];
        let mut frames = 0;
        let (rate, _, unit) = packet(&read(f, pos, 7)?)?;
        if let Some(words) = cache.as_ref().and_then(|c| c.read())
            && let Some((&n, points)) = words.split_first()
            && n > 0
            && n <= (end - base) / 7
            && points.len() == n.div_ceil(256) as usize
            && points.first() == Some(&base)
            && points.last()? < &end
            && points.windows(2).all(|v| v[0] < v[1])
        {
            anchors = points.to_vec();
            frames = n as usize;
            pos = end;
        }
        let missed = pos != end;
        f.seek(SeekFrom::Start(pos)).ok()?;
        while pos < end {
            if frames % 256 == 0 {
                index::active()?;
            }
            let mut h = [0; 7];
            f.read_exact(&mut h).ok()?;
            if end - pos == 128 && h.starts_with(b"TAG") {
                break;
            }
            let (r, n, u) = packet_span(f, pos, end, &h)?;
            if r != rate || u != unit || pos + n as u64 > end {
                return None;
            }
            if frames % 256 == 0 {
                anchors.push(pos)
            }
            pos += n as u64;
            frames += 1;
        }
        if missed && let Some(cache) = cache {
            cache.write(std::iter::once(frames as u64).chain(anchors.iter().copied()))
        }
        let (rate, unit) = if unit == 1024 {
            let (idx, nc, h, len) = aac::header(&read(f, base, 7)?)?;
            let unit = aac::unit(&read(f, base + h as u64, len - h)?, idx, nc)?;
            (rate * (unit / 1024), unit)
        } else {
            (rate, unit)
        };
        Some(Self {
            unit,
            rate,
            frames,
            end,
            anchors,
            next: 0,
            pos: base,
            mp: Default::default(),
            layer2: Default::default(),
            dolby: Default::default(),
            ad: Default::default(),
        })
    }
    pub(super) fn load<R: Read + Seek>(
        &mut self,
        f: &mut BufReader<R>,
        m: &mut Media,
        n: usize,
    ) -> Option<()> {
        let target = n / self.unit;
        if target != self.next {
            self.mp = Default::default();
            self.layer2 = Default::default();
            self.dolby = Default::default();
            self.ad = Default::default();
            let warm = if self.unit == 2048 {
                0
            } else {
                target.saturating_sub(if self.unit == 1152 || self.unit == 576 {
                    48
                } else if matches!(self.unit, 256 | 512 | 768 | 1536) {
                    ac3::preroll(self.unit)
                } else {
                    2
                })
            };
            self.next = warm / 256 * 256;
            self.pos = self.anchors[self.next / 256];
            while self.next < warm {
                let h = read(f, self.pos, 7)?;
                let (_, len, _) = packet_span(f, self.pos, self.end, &h)?;
                self.pos += len as u64;
                self.next += 1
            }
        }
        m.origin = target * self.unit;
        m.rate = self.rate as u32;
        m.samples.clear();
        while self.next < self.frames.min(target + 12) {
            let h = read(f, self.pos, 7)?;
            let (_, len, _) = packet_span(f, self.pos, self.end, &h)?;
            let b = read(f, self.pos, len)?;
            let before = m.samples.len();
            let result = if ac3::header(&b).is_some() {
                self.dolby.frame(&b, &mut m.samples)
            } else if let Some((_, _, table)) = mp2::header(&b) {
                mp2::frame(&b, table, &mut self.layer2, m)
            } else if self.unit == 1152 || self.unit == 576 {
                self.mp.frame(&b, &mut m.samples)
            } else {
                let (idx, nc, start, _) = aac::header(&b)?;
                self.ad.packet(&b[start..], idx, nc, &mut m.samples)
            };
            if self.next < target {
                m.samples.clear()
            } else if result.is_none() || m.samples.len() != before + self.unit {
                if !m.recovery {
                    return None;
                }
                m.samples.truncate(before);
                m.samples.resize(before + self.unit, [0.; 2]);
                m.recovered += 1;
                self.ad = Default::default();
                // Keep the MP3 bit reservoir for subsequent dependent frames.
                self.mp.reset_signal();
                self.layer2 = Default::default();
                self.dolby = Default::default();
            }
            self.pos += len as u64;
            self.next += 1
        }
        Some(())
    }
}
struct Flac {
    cache: Option<index::Cache>,
    saved: usize,
    info: Vec<u8>,
    anchors: Vec<(usize, u64)>,
    end: u64,
}
impl Drop for Flac {
    fn drop(&mut self) {
        if self.anchors.len() > self.saved
            && let Some(c) = &self.cache
        {
            c.write(self.anchors.iter().flat_map(|&(s, p)| [s as u64, p]))
        }
    }
}
impl Flac {
    fn load(&mut self, f: &mut BufReader<File>, m: &mut Media, n: usize) -> Option<()> {
        let i = self.anchors.partition_point(|&(sample, _)| sample <= n) - 1;
        let (mut start, mut pos) = self.anchors[i];
        let hint = be(&self.info, 6)? & 0xffffff;
        loop {
            let mut bytes = if hint == 0 { 65536 } else { hint }.min(1 << 20);
            let used = loop {
                let len = bytes.min(self.end.checked_sub(pos)? as usize);
                if len == 0 {
                    return None;
                }
                m.samples.clear();
                let data = read(f, pos, len)?;
                if let Some(used) = flac::decode_frames(m, &self.info, &data, true) {
                    break used;
                }
                if len < bytes || bytes >= 1 << 20 {
                    return None;
                }
                bytes *= 2
            };
            pos += used as u64;
            m.origin = start;
            start += m.samples.len();
            if start > self.anchors.last()?.0 && pos < self.end {
                self.anchors.push((start, pos))
            }
            if n < start {
                return Some(());
            }
        }
    }
}
