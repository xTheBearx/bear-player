//! Local media decoding, playback, repair and inspection for Bear Player.
//!
//! Use [`Media::decode`] for complete bytes, [`Media::open`] for a local file
//! or [`Media::playback`] for a source that can benefit from on-demand reads.
//! Decoding runs in the caller's process. The desktop application manages its
//! own worker isolation. Playback times are in seconds unless stated otherwise.
// Whoever reads files must not be able to overwrite memory. Only the modules
// marked below may do without the checks of the compiler.
#![deny(unsafe_code)]
#[macro_use]
mod wide;
mod aac;
mod ac3;
mod alac;
mod asf;
pub mod av1;
mod avc;
/// External PGS and VobSub bitmap subtitles and their display geometry.
pub mod bitmap;
mod bits;
mod camera;
/// Chapter times and titles from containers and text sidecars.
pub mod chapters;
mod codec;
#[cfg(test)]
mod codec_tests;
mod coeff;
#[allow(unsafe_code)]
mod color;
#[cfg(windows)]
#[allow(unsafe_code)]
pub mod com;
mod containers;
mod demux;
mod details;
#[doc(hidden)]
pub use color::{Basic, Card, Planes, Recipe};
pub use containers::native_pictures;
#[doc(hidden)]
pub use details::{Details, details};
#[doc(hidden)]
pub use movie::quick::Facts;
mod dts;
#[doc(hidden)]
pub use pool::decoding_threads;
/// DVD title paths, menu pictures and navigation for local DVD folders.
pub mod dvd;
mod ffv1;
mod flac;
pub mod font;
#[allow(unsafe_code)]
mod hardware;
#[cfg(windows)]
pub use hardware::SharedTexture;
#[cfg(any(windows, target_os = "linux"))]
pub use hardware::direct::DirectFrame;
#[cfg(target_os = "linux")]
pub use hardware::direct::DmaPlane;
#[doc(hidden)]
pub use hardware::names as decoding_devices;
mod hevc;
mod huffyuv;
mod idct;
mod images;
mod index;
mod inflate;
mod jpeg;
mod range;
mod vp6;
mod vp8;
mod vp9;
mod vvc;
pub use index::{open_interruptible, set_index_directory};
mod mc;
mod mdct;
mod mix;
mod movie;
mod mp2;
mod mp3;
mod mpeg;
mod mpeg4;
/// Network streams, temporary downloads and transfer settings.
pub mod network;
mod opus;
mod packets;
mod pcm;
mod photos;
pub use photos::Photo;
mod picture_digest;
mod pieces;
mod planar;
pub mod png;
#[allow(unsafe_code)]
mod pool;
mod qmf;
mod repair;
pub use repair::{RepairConfidence, RepairStats};
pub use repair::{RepairDepth, RepairOptions, RepairResult};
pub use repair::{RepairPreview, preview_repair};
pub use repair::{repair, repair_with_depth};
mod rtp;
mod sbr;
mod shape;
#[allow(unsafe_code)]
mod simd;
mod stream;
pub mod surround;
use surround::{Full, Pcm};
#[allow(unsafe_code)]
pub mod system;
/// Caption text, file extensions and playlist parsing.
pub mod text;
mod theora;
mod timing;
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
/// Decoder measurements for one 16 × 16 cell in a picture's inspection grid.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct BlockInfo {
    /// Quantisation parameter at the sampled block, in codec units.
    pub qp: i16,
    /// Horizontal and vertical motion in quarter pixels for each reference
    /// list. An unused list has no vector.
    pub motion: [Option<[i32; 2]>; 2],
    /// Large-block indicator from the AVC transform or HEVC coding depth.
    pub large: bool,
}
/// Per-picture decoder information collected when inspection is enabled.
#[derive(Clone, Debug)]
pub struct FrameInfo {
    /// Picture type such as I, P, B or IDR.
    pub kind: &'static str,
    /// Encoded picture size in bytes, or zero when unavailable.
    pub bytes: usize,
    /// Luma precision in bits per sample.
    pub depth: usize,
    /// Number of 16-pixel cells in a row of the coded grid.
    pub cols: usize,
    /// Left and top offsets of the visible picture in coded pixels.
    pub crop: [usize; 2],
    /// Row-major cell samples. Some interlaced pictures omit the grid.
    pub blocks: Vec<BlockInfo>,
}
/// Decoded media and its playback state. Streaming sources can retain open
/// files and decoders. Use the playback methods to load data beyond the
/// buffered frames and samples.
pub struct Media {
    /// Shared inspection data when the decoder provides it for the picture.
    pub info: Option<std::sync::Arc<FrameInfo>>,
    capture_info: bool,
    movie: Option<Box<movie::Movie>>,
    stream: Option<stream::Stream>,
    origin: usize,
    /// Audio sample frames per second.
    pub rate: u32,
    signal: color::Signal,
    /// Depth, sample layout and colours of the last picture.
    native: Option<(usize, color::Chroma, color::Signal)>,
    /// Pictures stay unconverted that this graphics card can convert.
    card: color::Card,
    /// A graphics card may decode.
    hardware: codec::Hardware,
    /// Buffered PCM frames, indexed relative to [`Self::origin`].
    pub samples: Pcm,
    /// First displayed field for interlaced content. Zero is top, one is
    /// bottom. Absent for progressive or unspecified order.
    pub first_field: Option<usize>,
    /// Buffered picture bytes in presentation order. The active output mode
    /// determines whether a picture uses RGB or native planes.
    pub frames: Vec<Vec<u8>>,
    /// Still or animated image data for the first RGB frame.
    pub photo: Option<Photo>,
    photos: photos::State,
    /// Displayed picture width in pixels.
    pub w: usize,
    /// Displayed picture height in pixels.
    pub h: usize,
    /// Width of a pixel over its height, or 0 if unknown.
    pub(crate) pixel: f64,
    /// Nominal frames per second. Use [`Self::timeline`] for variable timing.
    pub fps: f64,
    /// Presentation timing for converting picture indices to seconds.
    pub timeline: Timeline,
    recovery: bool,
    /// Audio or video decoding failures concealed during recovery.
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
            stream: None,
            origin: 0,
            rate: 48000,
            signal: Default::default(),
            native: None,
            card: color::Card::Nothing,
            hardware: Default::default(),
            samples: Pcm::default(),
            first_field: None,
            frames: vec![],
            photo: None,
            photos: Default::default(),
            w: 0,
            h: 0,
            pixel: 0.,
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
    /// Return the duration in seconds inferred from the source or the longest
    /// buffered track. A live source may only describe its current segment.
    pub fn duration(&self) -> f64 {
        if let Some(movie) = &self.movie {
            return movie.duration(self);
        }
        if let Some(d) = self.stream_duration() {
            return d;
        }
        (self.samples.len() as f64 / self.rate as f64)
            .max(self.timeline.duration(self.frames.len(), self.fps))
    }
    /// Open a local file, reading files up to 512 MiB into memory and using
    /// on-demand playback for larger inputs. Returns an error message on read
    /// failure or unsupported or damaged media.
    pub fn open(path: &std::path::Path) -> Result<Self, String> {
        if path.metadata().is_ok_and(|meta| meta.len() > LIMIT as u64) {
            return Self::playback(path);
        }
        Self::open_whole(path)
    }
    fn read_whole(path: &std::path::Path) -> Result<Vec<u8>, String> {
        use std::io::Read;
        let mut b = Vec::new();
        let file = crate::system::MediaFile::open(path).map_err(|e| e.to_string())?;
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
        Ok(b)
    }
    fn open_whole(path: &std::path::Path) -> Result<Self, String> {
        let b = Self::read_whole(path)?;
        Self::decode_file(&b, photos::targa(path)).ok_or_else(|| {
            let start = &b[..b.len().min(1 << 16)];
            match pcm::disguised(start).filter(|_| b.starts_with(b"RIFF")) {
                Some(name) => {
                    format!(
                        "This WAV file holds {name} for a digital output, which cannot be decoded"
                    )
                }
                None => format!("Unsupported or invalid file: {}", path.display()),
            }
        })
    }
    /// Decode complete bytes into owned media using content detection. Returns
    /// `None` when the format is unknown or the decoder rejects the input.
    pub fn decode(b: &[u8]) -> Option<Self> {
        Self::decode_file(b, false)
    }
    fn decode_file(b: &[u8], tga: bool) -> Option<Self> {
        if let Some(kind) = photos::detect(b, tga) {
            return photos::decode(kind, b);
        }
        let mut m = Self::default();
        match b.get(..4)? {
            [0x30, 0x26, 0xb2, 0x75] => asf::decode(&mut m, b)?,
            _ if wmv::vc1::probe(b) => wmv::vc1::decode(&mut m, b)?,
            b"ID3\x02" | b"ID3\x03" | b"ID3\x04"
                if b.get(mp3::offset(b)?..)?.starts_with(b"fLaC") =>
            {
                flac::decode(&mut m, b)?
            }
            _ if Self::packet_audio(b) => packets::decode(&mut m, b)?,
            b"OggS" => m.decode_ogg(b)?,
            b"fLaC" => flac::decode(&mut m, b)?,
            _ => m.decode_container(b)?,
        }
        (m.duration() > 0. && m.duration().is_finite()).then_some(m)
    }
    fn decode_container(&mut self, b: &[u8]) -> Option<()> {
        match b.get(..4)? {
            _ if pcm::Hidden::open(&mut std::io::Cursor::new(b)).is_some() => {
                movie::Movie::decode(self, b)?
            }
            b".snd" | b"FORM" | b"RF64" | b"BW64" | b"riff" => {
                return pcm::decode(self, b);
            }
            b"RIFF" if b.get(8..12)? == b"WAVE" => pcm::decode(self, b)?,
            b"YUV4" => self.y4m(b)?,
            _ => self.movie_or_audio(b)?,
        }
        Some(())
    }
    fn packet_audio(b: &[u8]) -> bool {
        b.starts_with(b"ID3")
            || ac3::header(b).is_some()
            || aac::header(b).is_some()
            || mp2::header(b).is_some()
            || mp3::header(b).is_some()
            || mp3::free(b).is_some()
    }
    fn decode_ogg(&mut self, b: &[u8]) -> Option<()> {
        // Video or index streams may precede the sound.
        let start = &b[..b.len().min(4096)];
        let has = |key: &[u8]| start.windows(key.len()).any(|w| w == key);
        if has(b"\x01vorbis") {
            vorbis::decode(self, b)
        } else if has(b"OpusHead") {
            let mut r = std::io::Cursor::new(b);
            let mut t = opus::Track::ogg(&mut r)?;
            let n = t.samples().filter(|&n| n <= LIMIT / 8)?;
            self.rate = 48000;
            t.load(&mut r, self, 0, n)
        } else {
            flac::ogg(self, b)
        }
    }
    fn movie_or_audio(&mut self, b: &[u8]) -> Option<()> {
        if movie::Movie::decode(self, b).is_none() {
            packets::searchable(b).then_some(())?;
            // Self-framing sound may follow unrelated bytes.
            *self = Self::default();
            packets::decode(self, b)?
        }
        Some(())
    }
    fn wave(&mut self, f: &[u8], d: &[u8]) -> Option<()> {
        let raw = f;
        let format = wave_format(f)?;
        let f = format.as_ref();
        match short(f, 0)? {
            10 => wmavoice::decode(self, f, d),
            0x162 | 0x163 => wmapro::decode(self, f, d),
            0x160 | 0x161 => wma::decode(self, f, d),
            0x50 | 0x55 => mp3::decode(self, d),
            0x2000 => ac3::decode(self, d),
            0xff | 0x1600 | 0x1610 => aac::decode(self, d),
            _ => {
                let format = pcm::Format::wave(raw)?;
                self.rate = format.rate as u32;
                format.decode(d, &mut self.samples)
            }
        }
    }
    /// Append interleaved PCM in the usual channel order.
    fn pcm(
        &mut self,
        data: &[u8],
        r: usize,
        c: usize,
        bits: usize,
        tag: usize,
        big: bool,
    ) -> Option<()> {
        if !(1..=64).contains(&c) {
            return None;
        }
        let format = pcm::Format::new(r, bits, tag, big, &mix::mask_order(0, c))?;
        if !data.len().is_multiple_of(format.stride) {
            return None;
        }
        self.rate = r as u32;
        format.decode(data, &mut self.samples)
    }
}
