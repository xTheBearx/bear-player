// Access fixed-stride streams by absolute sample or frame number.
use crate::system::MediaFile as File;
// Absolute positions keep seeks independent of the previous window.
pub(super) use super::packets::Compressed;
use super::*;
use std::{
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
};
enum Layout {
    Wmv(Box<asf::Video>),
    Asf(Box<asf::Reader>),
    Opus(opus::Track),
    Vorbis(Box<vorbis::Track>),
    Vc1(Box<wmv::vc1::Indexed>),
    Flac(flac::Stream),
    Audio(Box<Compressed>),
    Pcm(pcm::Format),
    Wma(wma::Track),
    Pro(wmapro::Track),
    Voice(Box<wmavoice::Track>),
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
    /// Self-framing sound which follows unrelated bytes.
    fn search(path: &Path) -> Option<Self> {
        let mut file = BufReader::new(File::open(path).ok()?);
        let end = file.get_ref().metadata().ok()?.len();
        let head = read(&mut file, 0, end.min(200) as usize)?;
        super::packets::searchable(&head).then_some(())?;
        let c = Compressed::index(&mut file, 0, end, None)?;
        Some(Self {
            count: c.count(),
            file,
            layout: Layout::Audio(Box::new(c)),
            base: 0,
            stride: 1,
        })
    }
    fn probe(path: &Path) -> Option<Self> {
        let mut file = BufReader::new(File::open(path).ok()?);
        let end = file.get_ref().metadata().ok()?.len();
        let h = read(&mut file, 0, 24)?;
        // Missing parts of a stream without positions of its own are filled
        // by another reader.
        let framed = h.starts_with(b"ID3")
            || aac::header(&h).is_some()
            || mp3::header(&h).is_some()
            || ac3::header(&h).is_some()
            || mp2::header(&h).is_some();
        if framed && demux::holes(path)? {
            return None;
        }
        let (layout, base, stride, len) = match &h[..4] {
            _ if h.starts_with(b"ID3")
                && read(&mut file, mp3::offset(&h)? as u64, 4).is_some_and(|b| b == b"fLaC") =>
            {
                let f = flac::Stream::open(&mut file)?;
                let count = f.count;
                (Layout::Flac(f), 0, 1, count)
            }
            _ if h.starts_with(b"ID3")
                || aac::header(&h).is_some()
                || mp3::header(&h).is_some()
                || ac3::header(&h).is_some()
                || mp2::header(&h).is_some()
                || mp3::free(&h).is_some() =>
            {
                let c = Compressed::index(&mut file, 0, end, index::Cache::for_file(path))?;
                let count = c.count();
                (Layout::Audio(Box::new(c)), 0, 1, count as u64)
            }
            [0x30, 0x26, 0xb2, 0x75] => {
                let mut input = demux::Input::new(Box::new(File::open(path).ok()?))?;
                return Self::film(path, &mut input);
            }
            b"OggS" => {
                let head = read(&mut file, 0, end.min(4096) as usize)?;
                let has = |key: &[u8]| head.windows(key.len()).any(|w| w == key);
                if demux::ogg::video(&head) {
                    return None;
                }
                if has(b"OpusHead") {
                    let t = opus::Track::ogg(&mut file)?;
                    let count = t.samples()?;
                    (Layout::Opus(t), 0, 1, count as u64)
                } else if has(b"\x01vorbis") {
                    let mut m = Media::default();
                    let t = vorbis::Track::ogg(&mut m, &mut file)?;
                    let count = t.samples as u64;
                    (Layout::Vorbis(Box::new(t)), m.rate as u64, 1, count)
                } else {
                    return None;
                }
            }
            _ if wmv::vc1::probe(&h) => {
                let c = wmv::vc1::Indexed::scan(&mut file)?;
                let n = c.count();
                (Layout::Vc1(Box::new(c)), 0, 1, n as u64)
            }
            b"fLaC" => {
                let f = flac::Stream::open(&mut file)?;
                let count = f.count;
                (Layout::Flac(f), 0, 1, count)
            }
            b"RIFF" | b"RF64" | b"BW64" | b"riff" | b"FORM" | b".snd" => {
                let s = pcm::Source::open(&mut file)?;
                let (p, end) = (s.pos, s.pos + s.len);
                match s.codec {
                    pcm::Codec::Samples(f) => {
                        let count = s.count?;
                        (Layout::Pcm(f), p, 1, count)
                    }
                    pcm::Codec::Wave(fmt) => match short(&fmt, 0)? {
                        10 => {
                            let t = wmavoice::Track::new(&fmt, s.len, &mut file, p)?;
                            let count = t.count();
                            (Layout::Voice(Box::new(t)), p, 1, count as u64)
                        }
                        0x162 | 0x163 => {
                            let t = wmapro::Track::new(&fmt, s.len, &mut file, p)?;
                            let count = t.count();
                            (Layout::Pro(t), p, 1, count as u64)
                        }
                        0x160 | 0x161 => {
                            let track = wma::Track::new(&fmt, s.len, &mut file, p)?;
                            let count = track.count();
                            (Layout::Wma(track), p, 1, count as u64)
                        }
                        0x50 | 0x55 | 0x2000 | 0xff | 0x1600 | 0x1610 => {
                            let c = Compressed::index(&mut file, p, end, None)?;
                            let count = c.count();
                            (Layout::Audio(Box::new(c)), 0, 1, count as u64)
                        }
                        _ => return None,
                    },
                }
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
                let color = field('C').unwrap_or("420");
                let (chroma, depth) = containers::layout(color.as_bytes())?;
                let samples = chroma.samples(w, h) * if depth == 8 { 1 } else { 2 };
                let alpha = usize::from(color.ends_with("alpha")) * w * h;
                (
                    Layout::Y4(header),
                    p,
                    6 + samples + alpha,
                    end.checked_sub(p)?,
                )
            }
            _ => return None,
        };
        if stride == 0
            || len == 0
            || matches!(layout, Layout::Y4(_)) && base.checked_add(len)? > end
            // The last picture may be cut off.
            || len < stride as u64
            || len % stride as u64 != 0 && !matches!(layout, Layout::Y4(_))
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
    /// A film or sound in an ASF file.
    fn film(path: &Path, input: &mut demux::Input) -> Option<Self> {
        let (layout, count) = match asf::open(path, input)? {
            asf::Known::Video(v) => {
                let count = v.count();
                (Layout::Wmv(v), count)
            }
            asf::Known::Audio(a, n) => (Layout::Asf(a), usize::try_from(n).ok()?),
        };
        Self::known(path, layout, count)
    }
    fn known(path: &Path, layout: Layout, count: usize) -> Option<Self> {
        (count > 0).then_some(Self {
            file: BufReader::new(File::open(path).ok()?),
            layout,
            base: 0,
            stride: 1,
            count,
        })
    }
    pub(super) fn wmv(&self) -> Option<&asf::Video> {
        match &self.layout {
            Layout::Wmv(v) => Some(v),
            _ => None,
        }
    }
    pub(super) fn wmv_mut(&mut self) -> Option<&mut asf::Video> {
        match &mut self.layout {
            Layout::Wmv(v) => Some(v),
            _ => None,
        }
    }
    fn fill(&mut self, m: &mut Media, n: usize) -> Option<()> {
        if let Layout::Wmv(v) = &mut self.layout {
            return v.load(m, n);
        }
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
        if let Layout::Asf(a) = &mut self.layout {
            return a.load(m, n);
        }
        let end = (n + 12288).min(self.count);
        if let Layout::Opus(t) = &mut self.layout {
            m.rate = 48000;
            return t.load(&mut self.file, m, n, end);
        }
        if let Layout::Vorbis(t) = &mut self.layout {
            m.rate = self.base as u32;
            return t.load(&mut self.file, m, n, end);
        }
        if let Layout::Vc1(c) = &mut self.layout {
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
        if let Layout::Pcm(f) = &self.layout {
            // Windows of about 32768 frames in whole blocks.
            let blocks = 32768usize.div_ceil(f.unit);
            let first = n / f.unit / blocks * blocks;
            m.origin = first * f.unit;
            m.rate = f.rate as u32;
            m.samples.clear();
            self.file
                .seek(SeekFrom::Start(self.base + (first * f.stride) as u64))
                .ok()?;
            let left = self.count - m.origin;
            let mut data = Vec::new();
            (&mut self.file)
                .take((blocks.min(left.div_ceil(f.unit)) * f.stride) as u64)
                .read_to_end(&mut data)
                .ok()?;
            f.decode(&data, &mut m.samples)?;
            // Damaged blocks may be short.
            m.samples.resize((blocks * f.unit).min(left));
            return Some(());
        }
        let bytes = read(
            &mut self.file,
            self.base + (n * self.stride) as u64,
            self.stride,
        )?;
        m.samples.clear();
        m.frames.clear();
        m.origin = n;
        match &self.layout {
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
            _ => return None,
        }
        Some(())
    }
}
impl Media {
    /// A film in an ASF file, of which only a part may be known.
    pub(super) fn wmv(path: &Path, video: asf::Video) -> Option<Self> {
        let count = video.count();
        let mut s = Stream::known(path, Layout::Wmv(Box::new(video)), count)?;
        let mut m = Self::default();
        s.fill(&mut m, 0)?;
        m.stream = Some(s);
        Some(m)
    }
    pub(super) fn into_wmv(self) -> Option<Box<asf::Video>> {
        match self.stream?.layout {
            Layout::Wmv(v) => Some(v),
            _ => None,
        }
    }
    /// All of an ASF file, read without haste.
    pub(super) fn wmv_whole(path: &Path) -> Option<Self> {
        let mut input = demux::Input::new(Box::new(File::open(path).ok()?))?;
        input.be_gentle();
        let mut s = Stream::film(path, &mut input)?;
        let mut m = Self::default();
        s.fill(&mut m, 0)?;
        m.stream = Some(s);
        Some(m)
    }
    /// Open a local media source for playback, preferring buffered decoding and
    /// falling back to a whole-file read. Initial probing and decoding can
    /// block. Returns a message on cancellation, read or format failure.
    pub fn playback(path: &Path) -> Result<Self, String> {
        // Photo containers also look like MP4, AVI or elementary video.
        if crate::photos::probe(path) {
            return crate::photos::playback(path);
        }
        if let Some(mut s) = Stream::probe(path) {
            let mut m = Self::default();
            s.fill(&mut m, 0).ok_or("Invalid stream")?;
            m.stream = Some(s);
            return Ok(m);
        }
        if let Some(m) = movie::Movie::open(path, 0)? {
            return Ok(m);
        }
        index::active().ok_or("Open cancelled")?;
        if let Some(mut s) = Stream::search(path) {
            let mut m = Self::default();
            s.fill(&mut m, 0).ok_or("Invalid stream")?;
            m.stream = Some(s);
            return Ok(m);
        }
        Self::open_whole(path)
    }
    /// Return whether the active stream is a fixed-layout YUV4MPEG picture
    /// sequence.
    pub fn fixed_video(&self) -> bool {
        self.stream
            .as_ref()
            .is_some_and(|s| matches!(s.layout, Layout::Y4(_)))
    }
    /// Return whether playback uses a movie, stream or animation decoder that
    /// can supply frames on demand, including from local files.
    pub fn is_streaming(&self) -> bool {
        let timed = self.stream.is_some() || self.movie.is_some();
        timed || self.photos.animation.is_some()
    }
    /// Absolute index of the first buffered sample or frame for the active
    /// playback window.
    pub fn origin(&self) -> usize {
        self.origin
    }
    /// Update the playback window for a zero-based picture index, or a sample
    /// index for an audio stream. May replace buffered data. A read or decode
    /// failure returns a message.
    pub fn prepare(&mut self, index: usize) -> Result<(), String> {
        if self.photos.animation.is_some() {
            return self.prepare_animation(index);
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
    /// Read a stereo pair by absolute sample index, refilling the playback
    /// window as needed. Returns silence if absent after a successful refill,
    /// or an error message if decoding fails.
    pub fn sample(&mut self, index: usize) -> Result<[f32; 2], String> {
        if self.movie.is_some() {
            if index < self.origin || index - self.origin >= self.samples.len() {
                self.movie_update(index, false)?
            }
        } else if self
            .stream
            .as_ref()
            .is_some_and(|s| matches!(s.layout, Layout::Wmv(_)))
        {
            if (index < self.origin || index - self.origin >= self.samples.len())
                && let Some(mut stream) = self.stream.take()
            {
                let ok = match &mut stream.layout {
                    Layout::Wmv(v) => v.sample(self, index),
                    _ => None,
                };
                self.stream = Some(stream);
                ok.ok_or("Invalid ASF audio")?;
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
    /// All channels of a sample that `sample` gave, if it has more than two.
    pub fn full(&self, index: usize) -> Option<Full> {
        self.samples.full(index.checked_sub(self.origin)?)
    }
    pub(super) fn stream_duration(&self) -> Option<f64> {
        let s = self.stream.as_ref()?;
        if let Layout::Wmv(v) = &s.layout {
            return Some(v.duration(self));
        }
        Some(if self.frames.is_empty() {
            s.count as f64 / self.rate as f64
        } else {
            self.timeline.duration(s.count, self.fps)
        })
    }
}

#[test]
fn y4_probe_counts_only_complete_pictures_and_bounds_dimensions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("odd-end.y4m");
    let mut bytes = b"YUV4MPEG2 W4 H2 F25:1 Ip A1:1 C420\n".to_vec();
    let base = bytes.len() as u64;
    bytes.extend(b"FRAME\n");
    bytes.extend([128; 12]);
    bytes.extend(b"FRAME\n");
    std::fs::write(&path, &bytes).unwrap();
    let stream = Stream::probe(&path).unwrap();
    assert_eq!((stream.base, stream.stride, stream.count), (base, 18, 1));
    drop(stream);
    std::fs::write(&path, b"YUV4MPEG2 W8193 H2 F25:1 Ip A1:1 C420\n").unwrap();
    assert!(Stream::probe(&path).is_none());
}

#[test]
fn pcm_probe_preserves_absolute_byte_offset_and_frame_count() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tiny.au");
    let mut bytes = b".snd".to_vec();
    for field in [28u32, 8, 3, 44100, 2] {
        bytes.extend(field.to_be_bytes());
    }
    bytes.extend([0; 12]);
    std::fs::write(&path, bytes).unwrap();
    let stream = Stream::probe(&path).unwrap();
    assert!(matches!(stream.layout, Layout::Pcm(_)));
    assert_eq!((stream.base, stream.count), (28, 2));
}
