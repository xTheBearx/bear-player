//! Synchronous video codecs and independent frame formats.
use super::*;
/// Each packet is decoded synchronously. Some decoders keep references
/// between packets while independent pictures require no reset on a seek.
pub(crate) enum Serial {
    Mpeg4(Box<mpeg4::Decoder>),
    Vp6(Box<vp6::Decoder>),
    /// Set up by the first headers, which containers may not repeat.
    Vc1(Option<Box<vc1::Decoder>>),
    Theora(Box<theora::Decoder>),
    Ffv1(Box<ffv1::Decoder>),
    Independent(Independent),
}
pub(crate) enum Independent {
    Prores(prores::Decoder),
    Dnx(vc3::Decoder),
    Dv(dv::Decoder),
    Jpeg,
    Huff(Box<huffyuv::Decoder>),
    Raw([u8; 4], Vec<u8>, usize),
}

impl Independent {
    fn new(t: &Track) -> Option<Self> {
        match t.codec {
            // The name tells the depth.
            Codec::Prores => Some(Self::Prores(prores::Decoder::new(&t.private))),
            Codec::Dnx => Some(Self::Dnx(Default::default())),
            Codec::Dv => Some(Self::Dv(Default::default())),
            Codec::Jpeg => Some(Self::Jpeg),
            Codec::Huff => {
                let d = huffyuv::Decoder::new(&t.private, t.bits, t.size[1])?;
                Some(Self::Huff(Box::new(d)))
            }
            Codec::Raw(four) => Some(Self::Raw(four, t.private.clone(), t.bits)),
            _ => None,
        }
    }

    fn decode(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        match self {
            Self::Prores(d) => d.picture(m, data)?,
            Self::Dnx(d) => d.picture(m, data)?,
            Self::Dv(d) => d.picture(m, data)?,
            Self::Jpeg => jpeg::frame(m, data)?,
            Self::Huff(d) => d.picture(m, data)?,
            Self::Raw(four, header, bits) => uncompressed::Format {
                four,
                header,
                bits: *bits,
            }
            .draw(m, data)?,
        }
        Some(())
    }
}
impl Serial {
    pub(super) fn new(t: &Track) -> Option<Self> {
        match t.codec {
            Codec::Mpeg4(f) => {
                let mut d = Box::new(mpeg4::Decoder::new(f).sized(t.size));
                if !t.private.is_empty() {
                    d.configure(&t.private);
                }
                Some(Self::Mpeg4(d))
            }
            Codec::Vp6(f) => Some(Self::Vp6(Box::new(vp6::Decoder::new(
                f, t.size, &t.private,
            )))),
            Codec::Vc1 => {
                let d = vc1::Decoder::new(&t.private, t.size[0], t.size[1]);
                Some(Self::Vc1(d.map(Box::new)))
            }
            Codec::Theora => {
                let d = theora::Decoder::new(&t.private, t.size[0], t.size[1])?;
                Some(Self::Theora(Box::new(d)))
            }
            Codec::Ffv1 => Some(Self::Ffv1(Box::new(ffv1::Decoder::new(&t.private)?))),
            _ => Independent::new(t).map(Self::Independent),
        }
    }
    pub(super) fn reset(&mut self) {
        match self {
            Self::Vc1(Some(d)) => d.reset(),
            Self::Vc1(None) => (),
            Self::Theora(d) => d.reset(),
            Self::Ffv1(d) => d.reset(),
            Self::Mpeg4(d) => d.reset(),
            Self::Vp6(d) => d.reset(),
            Self::Independent(_) => (),
        }
    }
    pub(super) fn configure(&mut self, data: &[u8]) {
        match self {
            Self::Theora(d) => d.change(data),
            Self::Mpeg4(d) => d.configure(data),
            Self::Vp6(_) | Self::Ffv1(_) | Self::Vc1(_) | Self::Independent(_) => (),
        }
    }
    pub(super) fn decode(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        match self {
            Self::Mpeg4(d) => {
                d.packet(m, data)?;
            }
            Self::Vp6(d) => d.packet(m, data)?,
            Self::Vc1(d) => vc1_packet(d, m, data)?,
            Self::Theora(d) => d.picture(m, data)?,
            Self::Ffv1(d) => d.picture(m, data)?,
            Self::Independent(d) => d.decode(m, data)?,
        }
        Some(())
    }
}
fn vc1_packet(d: &mut Option<Box<vc1::Decoder>>, m: &mut Media, data: &[u8]) -> Option<()> {
    if d.is_none() {
        *d = vc1::Decoder::new(data, m.w, m.h).map(Box::new)
    }
    d.as_mut()?.packet(m, data)
}
