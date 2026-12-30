// One interface to all decoders. Pictures come one per packet in decoding
// order. Sound packets append their sample frames.
use crate::{
    Media, aac, ac3, alac, av1, avc,
    camera::{dv, prores, vc3},
    demux::{Codec, Track, frames, raw},
    dts, ffv1, flac,
    hardware::Session,
    hevc, huffyuv, images, jpeg, le, mp2, mp3, mpeg, mpeg4, opus, pcm,
    pool::{Crew, Ticket},
    short, theora, vorbis, vp6, vp8, vp9, vvc,
    wmv::vc1,
};
/// A picture as it is shown.
#[derive(Default)]
pub(crate) struct Drawn {
    pub pixels: Vec<u8>,
    pub native: Option<(usize, crate::color::Chroma, crate::color::Signal)>,
}
/// What a packet gives that was decoded by a job.
#[derive(Default)]
pub(crate) struct Shot {
    /// Unless the packet shows nothing.
    pub pixels: Option<Pixels>,
    /// The field that is shown first, for interlaced pictures.
    pub field: Option<usize>,
    pub info: Option<std::sync::Arc<crate::FrameInfo>>,
}
type Draw = Box<dyn FnOnce() -> Option<Drawn> + Send>;
pub(crate) enum Pixels {
    Ready(Drawn),
    /// Pictures passed over on the way to another are not converted.
    Raw(Draw),
}
impl Shot {
    /// Set the picture, now if it is wanted. `draw` queues it in some media.
    pub fn show(
        &mut self,
        wanted: bool,
        draw: impl FnOnce() -> Option<Media> + Send + 'static,
    ) -> Option<()> {
        let draw = move || {
            let mut m = draw()?;
            Some(Drawn {
                pixels: m.frames.pop()?,
                native: m.native,
            })
        };
        self.pixels = Some(if wanted {
            Pixels::Ready(draw()?)
        } else {
            Pixels::Raw(Box::new(draw))
        });
        Some(())
    }
}
impl Pixels {
    pub fn draw(self) -> Option<Drawn> {
        match self {
            Self::Ready(d) => Some(d),
            Self::Raw(f) => f(),
        }
    }
}
impl Media {
    /// Empty media with the properties that matter for a decoded picture.
    pub(crate) fn apart(&self) -> Self {
        Self {
            w: self.w,
            h: self.h,
            fps: self.fps,
            signal: self.signal,
            card: self.card,
            recovery: self.recovery,
            capture_info: self.capture_info,
            ..Self::default()
        }
    }
}
pub(crate) enum Picture {
    /// The second value is the width of length fields, zero for start codes.
    Avc(Box<avc::Decoder>, usize),
    Hevc(Box<hevc::Decoder>, usize),
    Vvc(Box<vvc::Decoder>, usize),
    Vp8(Box<vp8::Decoder>),
    Vp9(Box<vp9::Decoder>),
    Av1(Box<av1::Decoder>),
    Mpeg(Box<mpeg::Decoder>),
    Mpeg4(Box<mpeg4::Decoder>),
    Vp6(Box<vp6::Decoder>),
    /// Set up by the first headers, which containers may not repeat.
    Vc1(Option<Box<vc1::Decoder>>),
    Prores(prores::Decoder),
    Dnx(vc3::Decoder),
    Dv(dv::Decoder),
    Jpeg,
    Theora(Box<theora::Decoder>),
    Ffv1(Box<ffv1::Decoder>),
    Huff(Box<huffyuv::Decoder>),
    Raw([u8; 4], Vec<u8>, usize),
}
impl Picture {
    pub fn new(m: &mut Media, t: &Track) -> Option<Self> {
        let mut p = match t.codec {
            Codec::Avc => Self::Avc(Box::default(), frames::nal_size(t)),
            Codec::Hevc => Self::Hevc(Box::default(), frames::nal_size(t)),
            Codec::Vvc => Self::Vvc(Box::default(), frames::nal_size(t)),
            Codec::Vp8 => Self::Vp8(Box::default()),
            Codec::Vp9 => Self::Vp9(Box::default()),
            Codec::Av1 => Self::Av1(Box::default()),
            Codec::Mpeg => Self::Mpeg(Box::default()),
            Codec::Mpeg4(f) => Self::Mpeg4(Box::new(mpeg4::Decoder::new(f).sized(t.size))),
            Codec::Vp6(f) => Self::Vp6(Box::new(vp6::Decoder::new(f, t.size, &t.private))),
            Codec::Vc1 => {
                let d = vc1::Decoder::new(&t.private, t.size[0], t.size[1]);
                return Some(Self::Vc1(d.map(Box::new)));
            }
            // The name tells the depth.
            Codec::Prores => return Some(Self::Prores(prores::Decoder::new(&t.private))),
            Codec::Dnx => Self::Dnx(Default::default()),
            Codec::Dv => Self::Dv(Default::default()),
            Codec::Jpeg => Self::Jpeg,
            Codec::Theora => {
                let d = theora::Decoder::new(&t.private, t.size[0], t.size[1])?;
                return Some(Self::Theora(Box::new(d)));
            }
            Codec::Ffv1 => return Some(Self::Ffv1(Box::new(ffv1::Decoder::new(&t.private)?))),
            Codec::Huff => {
                let d = huffyuv::Decoder::new(&t.private, t.bits, t.size[1])?;
                return Some(Self::Huff(Box::new(d)));
            }
            Codec::Raw(four) => Self::Raw(four, t.private.clone(), t.bits),
            _ => return None,
        };
        if !t.private.is_empty() {
            p.configure(m, &t.private)
        }
        Some(p)
    }
    /// Apply a configuration record or one parameter set. Damaged ones are
    /// left to be replaced by those between the pictures.
    pub fn configure(&mut self, m: &mut Media, data: &[u8]) {
        let record = |first: &[u8]| first.contains(&data[0]) && data.len() > 6;
        match self {
            _ if data.is_empty() => (),
            Self::Avc(d, size) => {
                if record(&[1]) {
                    if let Some(n) = d.config(m, data) {
                        *size = n
                    }
                } else if data.starts_with(&[0, 0]) {
                    for set in raw::sets(&Codec::Avc, data) {
                        d.nal(m, &set);
                    }
                } else {
                    d.nal(m, data);
                }
            }
            Self::Hevc(d, size) => {
                if record(&[0, 1]) && !data.starts_with(&[0, 0]) && data.len() > 22 {
                    if let Some(n) = d.config(m, data) {
                        *size = n
                    }
                } else if data.starts_with(&[0, 0]) {
                    for set in raw::sets(&Codec::Hevc, data) {
                        d.nal(m, &set);
                    }
                } else {
                    d.nal(m, data);
                }
            }
            Self::Vvc(d, size) => {
                if data[0] >> 3 == 31 {
                    if let Some(n) = d.config(m, data) {
                        *size = n
                    }
                } else if data.starts_with(&[0, 0, 0]) || data.starts_with(&[0, 0, 1]) {
                    for set in raw::sets(&Codec::Vvc, data) {
                        d.nal(m, &set);
                    }
                } else {
                    d.nal(m, data);
                }
            }
            Self::Av1(d) => {
                // Only the sequence header; it shows nothing.
                d.packet(m, data);
            }
            Self::Mpeg(d) => {
                d.picture(m, data);
            }
            Self::Theora(d) => d.change(data),
            Self::Mpeg4(d) => d.configure(data),
            _ => (),
        }
    }
    /// Forget earlier pictures, before decoding goes on elsewhere.
    pub fn reset(&mut self) {
        match self {
            Self::Avc(d, _) => d.reset(),
            Self::Hevc(d, _) => d.reset(),
            Self::Vvc(d, _) => d.reset(),
            Self::Vp8(d) => d.reset(),
            Self::Vc1(Some(d)) => d.reset(),
            Self::Vc1(None) => (),
            Self::Vp9(d) => d.reset(),
            Self::Av1(d) => d.reset(),
            Self::Mpeg(d) => d.reset(),
            Self::Theora(d) => d.reset(),
            Self::Ffv1(d) => d.reset(),
            Self::Mpeg4(d) => d.reset(),
            Self::Vp6(d) => d.reset(),
            Self::Prores(_) | Self::Dnx(_) | Self::Dv(_) => (),
            Self::Jpeg | Self::Raw(..) | Self::Huff(_) => (),
        }
    }
    /// Take what a packet that cannot be decoded has for later ones.
    pub fn prepare(&mut self, m: &mut Media, data: &[u8]) {
        if let Self::Vvc(d, size) = self {
            d.prepare(m, data, *size)
        }
    }
    /// The state between two packets, for decoders that work with a crew.
    pub fn save(&self) -> Option<Self> {
        match self {
            Self::Avc(d, size) => Some(Self::Avc(Box::new(d.save()?), *size)),
            Self::Hevc(d, size) => Some(Self::Hevc(Box::new(d.save()), *size)),
            Self::Vp8(d) => Some(Self::Vp8(Box::new(d.save()))),
            Self::Vp9(d) => Some(Self::Vp9(Box::new(d.save()))),
            Self::Av1(d) => Some(Self::Av1(Box::new(d.save()))),
            Self::Mpeg(d) => Some(Self::Mpeg(Box::new(d.save()?))),
            _ => None,
        }
    }
    /// Let a graphics card decode from the next key picture on, or stop that.
    /// Returns whether it is a format cards may know.
    pub fn equip(&mut self, card: Option<Session>) -> bool {
        *match self {
            Self::Avc(d, _) => &mut d.card,
            Self::Hevc(d, _) => &mut d.card,
            Self::Vp9(d) => &mut d.card,
            Self::Av1(d) => &mut d.card,
            _ => return false,
        } = card;
        true
    }
    /// Start to decode a packet on another thread. Pictures which are not
    /// `wanted` are kept as they are. When the result is None, or the job
    /// fails, the packet is unusual: go back to the state before it and use
    /// `packet`.
    pub fn start(
        &mut self,
        m: &mut Media,
        data: &[u8],
        crew: &Crew,
        wanted: bool,
    ) -> Option<Ticket<Shot>> {
        match self {
            Self::Avc(d, size) => d.start(m, data, *size, crew, wanted),
            Self::Hevc(d, size) => d.start(m, data, *size, crew, wanted),
            Self::Vp8(d) => d.start(m, data, crew, wanted),
            Self::Vp9(d) => d.start(m, data, crew, wanted),
            Self::Av1(d) => d.start(m, data, crew, wanted),
            Self::Mpeg(d) => d.start(m, data, crew, wanted),
            _ => None,
        }
    }
    /// Slices decoded so far, and those that ended exactly with their data.
    /// Only some codecs tell.
    pub fn slices(&self) -> [usize; 2] {
        match self {
            Self::Avc(d, _) => d.slices,
            Self::Hevc(d, _) => d.slices,
            Self::Mpeg4(d) => d.pictures,
            _ => [0; 2],
        }
    }
    /// Decode a packet. Returns whether it has a picture to show, which is
    /// then the last frame of the media.
    pub fn packet(&mut self, m: &mut Media, data: &[u8]) -> Option<bool> {
        let before = m.frames.len();
        match self {
            Self::Avc(d, size) => {
                d.packet(m, data, *size)?;
                if d.hidden {
                    m.frames.truncate(before)
                }
            }
            Self::Hevc(d, size) => {
                d.packet(m, data, *size)?;
                if d.hidden {
                    m.frames.truncate(before)
                }
            }
            Self::Vvc(d, size) => {
                d.packet(m, data, *size)?;
                if d.hidden {
                    m.frames.truncate(before)
                }
            }
            Self::Vp8(d) => {
                d.frame(m, data)?;
                if d.hidden {
                    m.frames.truncate(before)
                }
            }
            Self::Vp9(d) => d.packet(m, data)?,
            Self::Av1(d) => d.packet(m, data)?,
            Self::Mpeg(d) => d.picture(m, data)?,
            Self::Mpeg4(d) => {
                d.packet(m, data)?;
            }
            Self::Vp6(d) => d.packet(m, data)?,
            Self::Vc1(d) => {
                if d.is_none() {
                    *d = vc1::Decoder::new(data, m.w, m.h).map(Box::new)
                }
                d.as_mut()?.packet(m, data)?
            }
            Self::Prores(d) => d.picture(m, data)?,
            Self::Dnx(d) => d.picture(m, data)?,
            Self::Dv(d) => d.picture(m, data)?,
            Self::Jpeg => jpeg::frame(m, data)?,
            Self::Theora(d) => d.picture(m, data)?,
            Self::Ffv1(d) => d.picture(m, data)?,
            Self::Huff(d) => d.picture(m, data)?,
            Self::Raw(four, header, bits) => plain(m, four, header, *bits, data)?,
        }
        // One packet shows one picture at most.
        let n = m.frames.len();
        if n > before + 1 {
            m.frames.drain(before..n - 1);
        }
        Some(n > before)
    }
}
/// Uncompressed pictures of AVI, QuickTime and Matroska files.
fn plain(m: &mut Media, four: &[u8; 4], header: &[u8], bits: usize, d: &[u8]) -> Option<()> {
    let (w, h) = (m.w, m.h);
    if w == 0 || h == 0 {
        return None;
    }
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let upper = four.map(|c| c.to_ascii_uppercase());
    let packed = |order: [usize; 4]| -> Option<Vec<u8>> {
        // Two pixels share four bytes. Rows may be padded.
        let stride = if d.len() >= h * (cw * 4).next_multiple_of(4) && h > 0 {
            (d.len() / h / 4 * 4)
                .min((cw * 4).next_multiple_of(16))
                .max(cw * 4)
        } else {
            return None;
        };
        let stride = if d.len() == h * stride {
            stride
        } else {
            cw * 4
        };
        let mut out = vec![0; w * h + 2 * cw * h];
        let (y, c) = out.split_at_mut(w * h);
        let (u, v) = c.split_at_mut(cw * h);
        for (r, row) in d.chunks(stride).take(h).enumerate() {
            for (i, p) in row[..cw * 4].chunks_exact(4).enumerate() {
                y[r * w + 2 * i] = p[order[0]];
                if 2 * i + 1 < w {
                    y[r * w + 2 * i + 1] = p[order[2]]
                }
                u[r * cw + i] = p[order[1]];
                v[r * cw + i] = p[order[3]]
            }
        }
        Some(out)
    };
    let swap = |n: usize| -> Option<Vec<u8>> {
        // Red difference comes before blue difference.
        let y = d.get(..w * h)?;
        let c = d.get(w * h..w * h + 2 * n)?;
        Some([y, &c[n..], &c[..n]].concat())
    };
    let pairs = |first: usize| -> Option<Vec<u8>> {
        let y = d.get(..w * h)?;
        let c = d.get(w * h..w * h + 2 * cw * ch)?;
        let half = |k: usize| c.iter().skip(k).step_by(2).copied().collect::<Vec<_>>();
        Some([y, &half(first), &half(1 - first)].concat())
    };
    match &upper {
        b"I420" | b"IYUV" | b"J420" => {
            m.yuv(d, b"420")?;
        }
        b"YV12" => {
            m.yuv(&swap(cw * ch)?, b"420")?;
        }
        b"YV16" => {
            m.yuv(&swap(cw * h)?, b"422")?;
        }
        b"NV12" => {
            m.yuv(&pairs(0)?, b"420")?;
        }
        b"NV21" => {
            m.yuv(&pairs(1)?, b"420")?;
        }
        b"YUY2" | b"YUYV" | b"YUVS" => {
            m.yuv(&packed([0, 1, 2, 3])?, b"422")?;
        }
        b"YVYU" => {
            m.yuv(&packed([0, 3, 2, 1])?, b"422")?;
        }
        b"UYVY" | b"HDYC" | b"2VUY" | b"Y422" => {
            m.yuv(&packed([1, 0, 3, 2])?, b"422")?;
        }
        b"YUV2" => {
            // QuickTime stores signed colour differences here.
            let mut v = packed([0, 1, 2, 3])?;
            v[w * h..].iter_mut().for_each(|c| *c ^= 128);
            m.yuv(&v, b"422")?;
        }
        [0, 0, 0, 0] if header.len() >= 40 => {
            m.room()?;
            let rgb = images::dib(header, d)?;
            if rgb.len() != w * h * 3 {
                return None;
            }
            m.frames.push(rgb)
        }
        [0, 0, 0, 0] | b"RAW " => {
            let quick = four == b"raw ";
            let bits = if quick {
                bits & 63
            } else {
                short(header, 14).filter(|&b| b > 0).unwrap_or(24)
            };
            let line = (w * bits).div_ceil(8);
            let stride = if quick {
                (d.len() / h).max(line)
            } else {
                line.next_multiple_of(4)
            };
            let flip = !quick && le(header, 8).is_none_or(|h| (h as u32 as i32) > 0);
            m.room()?;
            let palette = header.get(40..).unwrap_or_default();
            let mut rgb = vec![0; w * h * 3];
            for (r, out) in rgb.chunks_exact_mut(w * 3).enumerate() {
                let r = if flip { h - 1 - r } else { r };
                let row = d.get(r * stride..r * stride + line)?;
                for (x, p) in out.chunks_exact_mut(3).enumerate() {
                    let value = match (bits, quick) {
                        (24, false) => [row[3 * x + 2], row[3 * x + 1], row[3 * x]],
                        (24, true) => [row[3 * x], row[3 * x + 1], row[3 * x + 2]],
                        (32, false) => [row[4 * x + 2], row[4 * x + 1], row[4 * x]],
                        (32, true) => [row[4 * x + 1], row[4 * x + 2], row[4 * x + 3]],
                        (16, _) => {
                            let b = [row[2 * x], row[2 * x + 1]];
                            let v = if quick {
                                u16::from_be_bytes(b)
                            } else {
                                u16::from_le_bytes(b)
                            };
                            // Mode 3 names its masks: five or six bits of green.
                            if le(header, 16) == Some(3) && le(header, 44) == Some(0x7e0) {
                                let [r, g, b] = [v >> 11, v >> 5 & 63, v & 31];
                                [r * 255 / 31, g * 255 / 63, b * 255 / 31].map(|v| v as u8)
                            } else {
                                [v >> 10 & 31, v >> 5 & 31, v & 31].map(|v| (v * 255 / 31) as u8)
                            }
                        }
                        (1 | 2 | 4 | 8, false) => {
                            let per = 8 / bits;
                            let v =
                                row[x / per] >> (8 - bits - x % per * bits) & (255 >> (8 - bits));
                            let c = palette.get(v as usize * 4..v as usize * 4 + 3)?;
                            [c[2], c[1], c[0]]
                        }
                        // Shades of grey from white to black.
                        (40 | 8, true) => [if bits == 40 { 255 - row[x] } else { row[x] }; 3],
                        _ => return None,
                    };
                    p.copy_from_slice(&value)
                }
            }
            m.frames.push(rgb)
        }
        _ => images::raw(m, &upper, d)?,
    }
    Some(())
}

pub(crate) enum Sound {
    /// Rate index and channel layout, absent when packets have headers.
    Aac(Box<aac::Decoder>, Option<(usize, usize)>),
    Latm(Box<aac::Decoder>, Option<aac::Latm>),
    Mpa(Box<mp2::Decoder>, Box<mp3::Decoder>),
    Dolby(Box<ac3::Decoder>),
    Dts(Box<dts::Decoder>),
    Opus(Box<opus::Stream>),
    Vorbis(Box<vorbis::Decoder>),
    Flac(flac::Info),
    Alac(alac::Info),
    Pcm(pcm::Format),
    /// Number of the pair of channels.
    Dv(usize),
}
impl Sound {
    /// The decoder and its output rate. `first` holds some packets.
    pub fn new(t: &Track, first: &[Vec<u8>]) -> Option<(Self, usize)> {
        Some(match t.codec {
            Codec::Aac if t.private.len() < 2 && first.iter().any(|b| aac::loas(b).is_some()) => {
                let mut d = Box::<aac::Decoder>::default();
                let mut layout = None;
                let mut out = crate::Pcm::default();
                first
                    .iter()
                    .find(|b| d.latm(b, &mut layout, &mut out).is_some());
                let rate = aac::RATES[layout?.idx] << d.enhanced as usize;
                d.restart();
                (Self::Latm(d, layout), rate)
            }
            Codec::Aac => {
                let config = if t.private.len() < 2 {
                    None
                } else {
                    Some(aac::config(&t.private)?)
                };
                let mut d = Self::Aac(Box::default(), config);
                // Band replication shows in the packets only.
                let mut rate = None;
                for b in first {
                    let core = match config {
                        Some(c) => c.0,
                        None => match aac::header(b) {
                            Some(h) => h.0,
                            None => continue,
                        },
                    };
                    if d.packet(b, &mut crate::Pcm::default()).is_some()
                        && let Self::Aac(d, _) = &d
                    {
                        rate = Some(aac::RATES[core] << d.enhanced as usize);
                        break;
                    }
                }
                d.reset();
                let rate = rate.or(config.map(|c| aac::RATES[c.0]))?;
                (d, rate)
            }
            Codec::Mpa => {
                let rate = first.iter().find_map(|b| {
                    mp2::header(b)
                        .map(|h| h.0)
                        .or_else(|| mp3::header(b).map(|h| h.0))
                })?;
                (Self::Mpa(Box::default(), Box::default()), rate)
            }
            Codec::Dolby => {
                let rate = first.iter().find_map(|b| ac3::header(&ac3::ordered(b)))?.0;
                (Self::Dolby(Box::default()), rate)
            }
            Codec::Dts => {
                let d = dts::Decoder::start(first)?;
                let rate = d.rate()?;
                (Self::Dts(Box::new(d)), rate)
            }
            Codec::Opus => (Self::Opus(Box::new(opus::Stream::new(&t.private)?)), 48000),
            Codec::Vorbis => {
                let (d, rate) = vorbis::Decoder::private(&t.private)?;
                (Self::Vorbis(Box::new(d)), rate as usize)
            }
            Codec::Flac => {
                let info = flac::Info::new(&t.private)?;
                let rate = info.rate;
                (Self::Flac(info), rate)
            }
            Codec::Alac => {
                let info = alac::Info::new(&t.private)?;
                let rate = info.rate;
                (Self::Alac(info), rate)
            }
            Codec::Pcm => {
                let f = t.pcm.clone()?;
                let rate = f.rate;
                (Self::Pcm(f), rate)
            }
            Codec::DvSound => (Self::Dv(*t.private.first()? as usize), t.rate),
            _ => return None,
        })
    }
    pub fn packet(&mut self, data: &[u8], out: &mut crate::Pcm) -> Option<()> {
        match self {
            Self::Aac(d, Some((i, n))) => d.packet(data, *i, *n, out),
            Self::Aac(d, None) => d.adts(data, out),
            Self::Latm(d, layout) => d.latm(data, layout, out),
            Self::Mpa(low, high) => {
                // A packet of some files holds several frames.
                let mut b = data;
                while b.len() > 4 {
                    let n = if let Some((_, n, _)) = mp2::header(b) {
                        low.frame(b.get(..n)?, out)?;
                        n
                    } else {
                        let (_, n) = mp3::header(b)?;
                        high.frame(b.get(..n)?, out)?;
                        n
                    };
                    b = &b[n..]
                }
                Some(())
            }
            Self::Dolby(d) => d.frame(&ac3::ordered(data), out),
            Self::Dts(d) => d.frame(data, out),
            Self::Opus(d) => d.packet(data, out),
            Self::Vorbis(d) => d.packet(data, out),
            Self::Flac(d) => d.frame(data, out).map(|_| ()),
            Self::Alac(d) => d.packet(data, out),
            Self::Pcm(f) => f.decode(data, out),
            Self::Dv(pair) => dv::sound(data, *pair, out),
        }
    }
    /// Sample frames of a packet, as far as its first bytes tell.
    pub fn length(&self, b: &[u8]) -> Option<usize> {
        match self {
            Self::Mpa(..) => {
                if let Some((_, _, table)) = mp2::header(b) {
                    return Some(if table == 5 { 384 } else { 1152 });
                }
                let (rate, _) = mp3::header(b)?;
                Some(if rate >= 32000 { 1152 } else { 576 })
            }
            Self::Dolby(_) => ac3::unit(&ac3::ordered(b)),
            Self::Dts(d) => d.length(b),
            Self::Opus(_) => opus::duration(b),
            Self::Alac(d) => Some(d.length()),
            _ => None,
        }
    }
    /// Whether the packets before the first one after a jump matter.
    pub fn preroll(&self, unit: usize) -> usize {
        match self {
            // Replicated bands build on the packets since their last header.
            Self::Aac(d, _) | Self::Latm(d, _) if d.adaptive() => 128,
            Self::Aac(..) | Self::Latm(..) | Self::Vorbis(_) => 2,
            Self::Mpa(..) => 48,
            Self::Dolby(_) => ac3::preroll(unit),
            // Lossless data may arrive some frames ahead of its use.
            Self::Dts(_) => 8,
            // Predicted band energies settle within 240 ms.
            Self::Opus(_) => 11520usize.div_ceil(unit.max(120)),
            Self::Flac(_) | Self::Alac(_) | Self::Pcm(_) | Self::Dv(_) => 0,
        }
    }
    pub fn reset(&mut self) {
        match self {
            Self::Aac(d, _) | Self::Latm(d, _) => d.restart(),
            Self::Mpa(a, b) => {
                a.reset();
                **b = Default::default()
            }
            Self::Dolby(d) => **d = Default::default(),
            Self::Dts(d) => d.reset(),
            Self::Opus(d) => d.reset(),
            Self::Vorbis(d) => d.reset(),
            Self::Flac(_) | Self::Alac(_) | Self::Pcm(_) | Self::Dv(_) => (),
        }
    }
    /// After a damaged packet. The bit reservoir of MP3 stays valid.
    pub fn stumble(&mut self) {
        match self {
            Self::Mpa(_, d) => d.reset_signal(),
            d => d.reset(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_pictures_without_a_size() {
        for (w, h) in [(0, 8), (8, 0), (0, 0)] {
            for four in [
                b"YUY2", b"UYVY", b"I420", b"YV12", b"NV12", b"Y800", b"RGB ", b"DIB ",
            ] {
                let mut m = Media::default();
                (m.w, m.h) = (w, h);
                assert!(plain(&mut m, four, &[], 24, &[1; 256]).is_none());
            }
        }
    }
}
