//! Codec display names, with explicit routing for each supported format.
use super::*;
impl Codec {
    pub fn name(&self) -> &str {
        match self {
            Self::Avc | Self::Hevc | Self::Vvc | Self::Mpeg | Self::Mpeg4(_) | Self::Vc1 => {
                self.stream_name()
            }
            Self::Vp6(_) | Self::Vp8 | Self::Vp9 | Self::Av1 | Self::Theora => self.web_name(),
            Self::Jpeg
            | Self::Ffv1
            | Self::Huff
            | Self::Prores
            | Self::Dnx
            | Self::Dv
            | Self::Raw(_) => self.capture_name(),
            Self::Aac | Self::Mpa | Self::Dolby | Self::Dts | Self::Opus | Self::Vorbis => {
                self.compressed_audio_name()
            }
            Self::Flac | Self::Alac | Self::Pcm | Self::DvSound => self.studio_audio_name(),
            Self::Text => "Text",
            Self::Script => "SubStation Alpha",
            Self::Other(name) => name,
        }
    }
    fn stream_name(&self) -> &str {
        match self {
            Self::Avc => "H.264 / AVC",
            Self::Hevc => "H.265 / HEVC",
            Self::Vvc => "H.266 / VVC",
            Self::Mpeg => "MPEG-1/2 video",
            Self::Mpeg4(f) => f.name(),
            Self::Vc1 => "VC-1",
            _ => unreachable!("stream codecs only"),
        }
    }
    fn web_name(&self) -> &str {
        match self {
            Self::Vp8 => "VP8",
            Self::Vp9 => "VP9",
            Self::Av1 => "AV1",
            Self::Vp6(_) => "On2 VP6",
            Self::Theora => "Theora",
            _ => unreachable!("web codecs only"),
        }
    }
    fn capture_name(&self) -> &str {
        match self {
            Self::Jpeg => "Motion JPEG",
            Self::Ffv1 => "FFV1",
            Self::Huff => "HuffYUV",
            Self::Prores => "Apple ProRes",
            Self::Dnx => "Avid DNxHD (VC-3)",
            Self::Dv => "DV",
            Self::Raw(_) => "Uncompressed video",
            _ => unreachable!("capture codecs only"),
        }
    }
    fn compressed_audio_name(&self) -> &str {
        match self {
            Self::Aac => "AAC",
            Self::Mpa => "MPEG audio",
            Self::Dolby => "Dolby Digital",
            Self::Dts => "DTS",
            Self::Opus => "Opus",
            Self::Vorbis => "Vorbis",
            _ => unreachable!("compressed audio only"),
        }
    }
    fn studio_audio_name(&self) -> &str {
        match self {
            Self::Flac => "FLAC",
            Self::Alac => "Apple Lossless",
            Self::Pcm => "PCM",
            Self::DvSound => "DV audio",
            _ => unreachable!("studio audio only"),
        }
    }
}

#[test]
fn names_cover_every_video_family_and_variant_labels() {
    use Codec::*;
    let codecs = [
        Avc,
        Hevc,
        Vvc,
        Vp8,
        Vp9,
        Av1,
        Mpeg,
        Mpeg4(Flavour::Intel),
        Vp6(Form::Alpha),
        Jpeg,
        Theora,
        Ffv1,
        Huff,
        Vc1,
        Prores,
        Dnx,
        Dv,
        Raw(*b"I420"),
    ];
    for c in codecs {
        assert!(!c.name().is_empty(), "{c:?}");
    }
    assert_eq!(Mpeg4(Flavour::Intel).name(), "Intel H.263");
}

#[test]
fn names_cover_sound_subtitles_and_custom_labels() {
    use Codec::*;
    for c in [
        Aac, Mpa, Dolby, Dts, Opus, Vorbis, Flac, Alac, Pcm, DvSound, Text, Script,
    ] {
        assert!(!c.name().is_empty(), "{c:?}");
    }
    assert_eq!(Other("external".into()).name(), "external");
}
