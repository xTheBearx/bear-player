mod aac;
mod ac3;
pub mod av1;
mod avc;
pub mod bitmap;
mod bits;
pub mod chapters;
mod coeff;
mod color;
mod containers;
#[doc(hidden)]
pub use containers::native_pictures;
pub mod dvd;
mod flac;
mod hevc;
mod images;
mod index;
mod inflate;
mod jpeg;
mod range;
mod vp8;
mod vp9;
pub use index::{open_interruptible, set_index_directory};
mod mix;
mod movie;
mod mp2;
mod mp3;
mod mpeg;
pub mod network;
mod opus;
pub mod png;
mod qmf;
mod rtp;
mod sbr;
mod stream;
pub mod text;
mod timing;
mod transport;
mod vorbis;
mod wma;
#[cfg(feature = "wma-trace")]
#[doc(hidden)]
pub mod wma_trace {
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    thread_local! {
        static MODES: RefCell<BTreeSet<&'static str>> = const { RefCell::new(BTreeSet::new()) };
    }

    pub(crate) fn record(mode: &'static str) {
        MODES.with_borrow_mut(|set| {
            set.insert(mode);
        });
    }

    pub fn take() -> BTreeSet<&'static str> {
        MODES.take()
    }
}
mod wmalossless;
mod wmapro;
mod wmavoice;
mod wmv;
pub use timing::Timeline;
#[derive(Clone, Debug)]
pub struct BlockInfo {
    pub qp: i16,
    pub motion: [Option<[i32; 2]>; 2],
    pub large: bool,
}
#[derive(Clone, Debug)]
pub struct FrameInfo {
    pub kind: &'static str,
    pub bytes: usize,
    pub depth: usize,
    pub cols: usize,
    pub crop: [usize; 2],
    pub blocks: Vec<BlockInfo>,
}
pub struct Media {
    pub info: Option<std::sync::Arc<FrameInfo>>,
    capture_info: bool,
    movie: Option<Box<movie::Movie>>,
    system: Option<Box<transport::System>>,
    stream: Option<stream::Stream>,
    origin: usize,
    pub rate: u32,
    signal: color::Signal,
    pub samples: Vec<[f32; 2]>,
    pub first_field: Option<usize>,
    pub frames: Vec<Vec<u8>>,
    pub w: usize,
    pub h: usize,
    pub fps: f64,
    pub timeline: Timeline,
    recovery: bool,
    pub recovered: u64,
    rtp: Option<Box<rtp::Stream>>,
    radio: Option<Box<network::Radio>>,
    hls: Option<network::hls::Live>,
    temporary: Option<network::Temp>,
}
const LIMIT: usize = 512 * 1024 * 1024;
fn le(b: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(p..p + 4)?.try_into().ok()?) as usize)
}
fn be(b: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_be_bytes(b.get(p..p + 4)?.try_into().ok()?) as usize)
}
// WAVEFORMATEXTENSIBLE wraps the codec tag in a subtype GUID. Keep
// codec-specific bytes after the 22-byte extension, including WMA flags.
fn wave_format(f: &[u8]) -> Option<std::borrow::Cow<'_, [u8]>> {
    if short(f, 0)? != 0xfffe {
        return Some(std::borrow::Cow::Borrowed(f));
    }
    let extra = short(f, 16)?.checked_sub(22)?;
    if f.get(26..40)? != [0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113] {
        return None;
    }
    let mut fmt = f[..18].to_vec();
    fmt[..2].copy_from_slice(&f[24..26]);
    fmt[16..18].copy_from_slice(&(extra as u16).to_le_bytes());
    fmt.extend_from_slice(f.get(40..40 + extra)?);
    Some(std::borrow::Cow::Owned(fmt))
}

#[test]
fn extended_wave_subtype_preserves_private_data() {
    let mut header = [0u8; 58];
    header[..2].copy_from_slice(&0xfffeu16.to_le_bytes());
    header[16] = 40;
    header[24..40].copy_from_slice(&[98, 1, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    header[54] = 64;
    let f = wave_format(&header).unwrap();
    assert_eq!(short(&f, 0), Some(0x162));
    assert_eq!(short(&f, 16), Some(18));
    assert_eq!(f[18..], header[40..]);
    for n in 2..header.len() {
        assert!(wave_format(&header[..n]).is_none());
    }
    header[16] = 21;
    assert!(wave_format(&header).is_none());
    header[16] = 40;
    header[39] ^= 1;
    assert!(wave_format(&header).is_none());
}

fn short(b: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize)
}
fn chunks(mut b: &[u8], big: bool) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let n = if big { be(b, 4)? } else { le(b, 4)? };
        let pair = (&b[..4], b.get(8..8 + n)?);
        b = b.get(8 + n + n % 2..).unwrap_or_default();
        Some(pair)
    })
}
impl Default for Media {
    fn default() -> Self {
        Self {
            movie: None,
            info: None,
            capture_info: false,
            system: None,
            stream: None,
            origin: 0,
            rate: 48000,
            signal: Default::default(),
            samples: vec![],
            first_field: None,
            frames: vec![],
            w: 0,
            h: 0,
            fps: 1.,
            timeline: Default::default(),
            recovery: false,
            recovered: 0,
            radio: None,
            rtp: None,
            hls: None,
            temporary: None,
        }
    }
}
impl Media {
    /// Opt into timed concealment after a successful strict probe.
    pub fn enable_recovery(&mut self) {
        self.recovery = true;
    }
    pub fn duration(&self) -> f64 {
        if let Some(s) = &self.system {
            return s.duration(self);
        }
        if let Some(movie) = &self.movie {
            return movie.duration(self);
        }
        if let Some(d) = self.stream_duration() {
            return d;
        }
        (self.samples.len() as f64 / self.rate as f64)
            .max(self.timeline.duration(self.frames.len(), self.fps))
    }
    pub fn open(path: &std::path::Path) -> Result<Self, String> {
        if path.metadata().is_ok_and(|meta| meta.len() > LIMIT as u64) {
            return Self::playback(path);
        }
        Self::open_whole(path)
    }
    fn open_whole(path: &std::path::Path) -> Result<Self, String> {
        use std::io::Read;
        let mut b = Vec::new();
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        if file.metadata().is_ok_and(|meta| meta.len() > LIMIT as u64) {
            return Err(format!(
                "Cannot stream {}. The container or codec is unsupported or the file is damaged.",
                path.display()
            ));
        }
        file.take(LIMIT as u64 + 1)
            .read_to_end(&mut b)
            .map_err(|e| e.to_string())?;
        if b.len() > LIMIT {
            return Err("File exceeds 512 MiB".into());
        }
        Self::decode(&b).ok_or_else(|| format!("Unsupported or invalid file: {}", path.display()))
    }
    pub fn decode(b: &[u8]) -> Option<Self> {
        let mut m = Self::default();
        match b.get(..4)? {
            _ if b.starts_with(&[255, 216, 255]) => images::jpeg(&mut m, b)?,
            [0x30, 0x26, 0xb2, 0x75] => transport::asf::decode(&mut m, b)?,
            b"DKIF" => movie::Movie::decode(&mut m, b)?,
            b"GIF8" => images::gif(&mut m, b)?,
            _ if b.starts_with(b"BM") => images::bmp(&mut m, b)?,
            b"\x89PNG" => png::decode(&mut m, b)?,
            _ if (b[0] == 71 && b.get(188) == Some(&71) && b.len() % 188 == 0)
                || (b.get(4) == Some(&71) && b.get(196) == Some(&71) && b.len() % 192 == 0) =>
            {
                transport::decode(&mut m, b)?
            }
            [0, 0, 1, 186] => transport::program(&mut m, b)?,
            [0, 0, 1, 179] => mpeg::decode(&mut m, b)?,
            _ if b.starts_with(&[0, 0, 1]) || b.starts_with(&[0, 0, 0, 1]) => {
                if b.windows(5)
                    .take(128)
                    .any(|x| x[0..3] == [0, 0, 1] && matches!(x[3], 64 | 66) && x[4] == 1)
                {
                    hevc::annex(&mut m, b)?
                } else {
                    avc::annex(&mut m, b)?
                }
            }
            [11, 119, _, _] => ac3::decode(&mut m, b)?,
            _ if aac::header(b).is_some() => aac::decode(&mut m, b)?,
            _ if mp2::header(b).is_some() => mp2::decode(&mut m, b)?,
            _ if b.starts_with(b"ID3") || mp3::header(b).is_some() => mp3::decode(&mut m, b)?,
            b"OggS" => {
                // Video or index streams may precede the sound.
                let start = &b[..b.len().min(4096)];
                let has = |key: &[u8]| start.windows(key.len()).any(|w| w == key);
                if has(b"\x01vorbis") {
                    vorbis::decode(&mut m, b)?
                } else if has(b"OpusHead") {
                    movie::Movie::decode(&mut m, b)?
                } else {
                    flac::ogg(&mut m, b)?
                }
            }
            b"fLaC" => flac::decode(&mut m, b)?,
            b"RIFF" if b.get(8..12)? == b"WAVE" => {
                let mut fmt = None;
                for (k, d) in chunks(&b[12..], false) {
                    match k {
                        b"fmt " => fmt = Some(d),
                        b"data" => m.wave(fmt?, d)?,
                        _ => (),
                    }
                }
            }
            b".snd" => {
                let off = be(b, 4)?;
                let len = be(b, 8)?;
                let (tag, bits) = match be(b, 12)? {
                    1 => (7, 8),
                    2..=5 => (1, (be(b, 12)? - 1) * 8),
                    6 => (3, 32),
                    7 => (3, 64),
                    27 => (6, 8),
                    _ => return None,
                };
                let data = b.get(off..)?;
                m.pcm(
                    if len == 0xffffffff {
                        data
                    } else {
                        data.get(..len)?
                    },
                    be(b, 16)?,
                    be(b, 20)?,
                    bits,
                    tag,
                    true,
                )?
            }
            b"FORM" if b.get(8..12)? == b"AIFF" => {
                let mut fmt = None;
                for (k, d) in chunks(&b[12..], true) {
                    match k {
                        b"COMM" => {
                            let exp =
                                usize::from(u16::from_be_bytes(d.get(8..10)?.try_into().ok()?));
                            let rate = be(d, 10)?
                                .checked_shr(16414usize.checked_sub(exp)?.try_into().ok()?)?;
                            fmt = Some((rate, be(d, 0)? >> 16, be(d, 6)? >> 16))
                        }
                        b"SSND" => {
                            let (r, c, s) = fmt?;
                            m.pcm(d.get(8 + be(d, 0)?..)?, r, c, s, 1, true)?
                        }
                        _ => (),
                    }
                }
            }
            b"YUV4" => m.y4m(b)?,
            b"RIFF" if b.get(8..12)? == b"AVI " => m.avi(&b[12..])?,
            [26, 69, 223, 163] => {
                if movie::Movie::decode(&mut m, b).is_none() {
                    m = Self::default();
                    m.matroska(b)?
                }
            }
            _ => {
                if movie::Movie::decode(&mut m, b).is_none() {
                    m = Self::default();
                    m.mov(b)?
                }
            }
        }
        (m.duration() > 0. && m.duration().is_finite()).then_some(m)
    }
    fn wave(&mut self, f: &[u8], d: &[u8]) -> Option<()> {
        let format = wave_format(f)?;
        let f = format.as_ref();
        let tag = short(f, 0)?;
        if tag == 10 {
            return wmavoice::decode(self, f, d);
        }
        if matches!(tag, 0x162 | 0x163) {
            return wmapro::decode(self, f, d);
        }
        if matches!(tag, 0x160 | 0x161) {
            return wma::decode(self, f, d);
        }
        self.pcm(d, le(f, 4)?, short(f, 2)?, short(f, 14)?, tag, false)
    }
    fn pcm(
        &mut self,
        data: &[u8],
        r: usize,
        c: usize,
        bits: usize,
        tag: usize,
        big: bool,
    ) -> Option<()> {
        if !(1..=2).contains(&c)
            || !(1..=384000).contains(&r)
            || !matches!(
                (tag, bits),
                (1, 8 | 16 | 24 | 32) | (3, 32 | 64) | (6 | 7, 8)
            )
        {
            return None;
        }
        let size = bits / 8;
        if !data.len().is_multiple_of(size * c)
            || self.samples.len() + data.len() / (size * c) > LIMIT / 8
        {
            return None;
        }
        self.rate = r as u32;
        let sample = |s: &[u8]| {
            let mut n = 0u64;
            for i in 0..size {
                n = n * 256 + s[if big { i } else { size - 1 - i }] as u64
            }
            let v = match tag {
                3 if bits == 32 => f32::from_bits(n as u32),
                3 => f64::from_bits(n) as f32,
                6 | 7 => {
                    let a = n as i32 ^ if tag == 7 { 255 } else { 85 };
                    let e = (a >> 4) & 7;
                    let q = (a & 15) * 16;
                    let mag = if tag == 7 {
                        (((q / 2) + 132) << e) - 132
                    } else if e == 0 {
                        q + 8
                    } else {
                        (q + 264) << (e - 1)
                    };
                    (if (a & 128 == 0) == (tag == 6) {
                        -mag
                    } else {
                        mag
                    }) as f32
                        / 32768.
                }
                _ if bits == 8 && !big => (n as f32 - 128.) / 128.,
                _ => ((n << (64 - bits)) as i64) as f32 / 9223372036854775808.,
            };
            if v.is_finite() { v.clamp(-1., 1.) } else { 0. }
        };
        for f in data.chunks_exact(size * c) {
            self.samples.push([sample(f), sample(&f[(c - 1) * size..])])
        }
        Some(())
    }
}
