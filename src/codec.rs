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
mod audio;
mod uncompressed;
pub(crate) use audio::Sound;

fn parameter_sets(codec: Codec, data: &[u8], annex_b: bool, mut nal: impl FnMut(&[u8])) {
    if annex_b {
        for set in raw::sets(&codec, data) {
            nal(&set);
        }
    } else {
        nal(data);
    }
}
fn update_size(size: &mut usize, new: Option<usize>) {
    if let Some(n) = new {
        *size = n;
    }
}

/// A picture as it is shown.
#[derive(Clone, Default)]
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
    #[cfg(any(windows, target_os = "linux"))]
    Direct(crate::DirectFrame),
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
            #[cfg(any(windows, target_os = "linux"))]
            Self::Direct(frame) => frame.draw(),
        }
    }
}
mod drawing;
pub(crate) use drawing::{Hardware, Queued};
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
    fn configured(t: &Track) -> Option<Self> {
        match t.codec {
            Codec::Vc1 => {
                let d = vc1::Decoder::new(&t.private, t.size[0], t.size[1]);
                Some(Self::Vc1(d.map(Box::new)))
            }
            // The name tells the depth.
            Codec::Prores => Some(Self::Prores(prores::Decoder::new(&t.private))),
            Codec::Dnx => Some(Self::Dnx(Default::default())),
            Codec::Dv => Some(Self::Dv(Default::default())),
            Codec::Jpeg => Some(Self::Jpeg),
            Codec::Theora => {
                let d = theora::Decoder::new(&t.private, t.size[0], t.size[1])?;
                Some(Self::Theora(Box::new(d)))
            }
            Codec::Ffv1 => Some(Self::Ffv1(Box::new(ffv1::Decoder::new(&t.private)?))),
            Codec::Huff => {
                let d = huffyuv::Decoder::new(&t.private, t.bits, t.size[1])?;
                Some(Self::Huff(Box::new(d)))
            }
            _ => None,
        }
    }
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
            Codec::Raw(four) => Self::Raw(four, t.private.clone(), t.bits),
            _ => return Self::configured(t),
        };
        if !t.private.is_empty() {
            p.configure(m, &t.private)
        }
        Some(p)
    }
    /// Apply a configuration record or one parameter set. Damaged ones are
    /// left to be replaced by those between the pictures.
    pub fn configure(&mut self, m: &mut Media, data: &[u8]) {
        let Some(&first) = data.first() else { return };
        let start = data.starts_with(&[0, 0]);
        match self {
            Self::Avc(d, size) if first == 1 && data.len() > 6 => {
                update_size(size, d.config(m, data))
            }
            Self::Hevc(d, size) if first <= 1 && !start && data.len() > 22 => {
                update_size(size, d.config(m, data))
            }
            Self::Vvc(d, size) if first >> 3 == 31 => update_size(size, d.config(m, data)),
            Self::Avc(d, _) => parameter_sets(Codec::Avc, data, start, |set| {
                d.nal(m, set);
            }),
            Self::Hevc(d, _) => parameter_sets(Codec::Hevc, data, start, |set| {
                d.nal(m, set);
            }),
            Self::Vvc(d, _) => {
                parameter_sets(Codec::Vvc, data, matches!(data, [0, 0, 0 | 1, ..]), |set| {
                    d.nal(m, set);
                })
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
        if self.decode(m, data)? {
            m.frames.truncate(before);
        }
        // One packet shows one picture at most.
        let n = m.frames.len();
        if n > before + 1 {
            m.frames.drain(before..n - 1);
        }
        Some(n > before)
    }

    /// Decode one packet and report whether the decoder marks it hidden.
    fn decode(&mut self, m: &mut Media, data: &[u8]) -> Option<bool> {
        match self {
            Self::Avc(d, size) => {
                d.packet(m, data, *size)?;
                return Some(d.hidden);
            }
            Self::Hevc(d, size) => {
                d.packet(m, data, *size)?;
                return Some(d.hidden);
            }
            Self::Vvc(d, size) => {
                d.packet(m, data, *size)?;
                return Some(d.hidden);
            }
            Self::Vp8(d) => {
                d.frame(m, data)?;
                return Some(d.hidden);
            }
            Self::Vp9(d) => d.packet(m, data)?,
            Self::Av1(d) => d.packet(m, data)?,
            Self::Mpeg(d) => d.picture(m, data)?,
            Self::Mpeg4(d) => {
                d.packet(m, data)?;
            }
            Self::Vp6(d) => d.packet(m, data)?,
            Self::Vc1(d) => vc1_packet(d, m, data)?,
            Self::Prores(d) => d.picture(m, data)?,
            Self::Dnx(d) => d.picture(m, data)?,
            Self::Dv(d) => d.picture(m, data)?,
            Self::Jpeg => jpeg::frame(m, data)?,
            Self::Theora(d) => d.picture(m, data)?,
            Self::Ffv1(d) => d.picture(m, data)?,
            Self::Huff(d) => d.picture(m, data)?,
            Self::Raw(four, header, bits) => uncompressed::Format {
                four,
                header,
                bits: *bits,
            }
            .draw(m, data)?,
        }
        Some(false)
    }
}
fn vc1_packet(d: &mut Option<Box<vc1::Decoder>>, m: &mut Media, data: &[u8]) -> Option<()> {
    if d.is_none() {
        *d = vc1::Decoder::new(data, m.w, m.h).map(Box::new)
    }
    d.as_mut()?.packet(m, data)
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
                let mut decoder = Picture::Raw(*four, vec![], 24);
                assert!(decoder.packet(&mut m, &[1; 256]).is_none());
            }
        }
    }

    #[test]
    fn uncompressed_packet_shows_one_complete_frame_only() {
        let mut decoder = Picture::Raw(*b"raw ", vec![], 24);
        let mut m = Media::default();
        (m.w, m.h) = (2, 1);
        assert_eq!(decoder.packet(&mut m, &[1, 2, 3, 4, 5, 6]), Some(true));
        assert_eq!(decoder.packet(&mut m, &[1, 2, 3]), None);
        assert_eq!(m.frames, [vec![1, 2, 3, 4, 5, 6]]);
    }
}
