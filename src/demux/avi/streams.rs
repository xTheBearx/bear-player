//! Interpret AVI bitmap, WAVE and stream descriptions.
use super::*;
/// Codec and trailing private data of a bitmap header.
pub fn picture(f: &[u8]) -> Option<(Codec, Vec<u8>)> {
    let four: [u8; 4] = f.get(16..20)?.try_into().ok()?;
    let upper = four.map(|c| c.to_ascii_uppercase());
    let codec = match &upper {
        b"APCN" | b"APCH" | b"APCS" | b"APCO" | b"AP4H" | b"AP4X" => {
            return Some((Codec::Prores, four.to_ascii_lowercase().to_vec()));
        }
        b"VP30" | b"VP31" => return Some((Codec::Theora, b"VP3".to_vec())),
        b"H264" | b"X264" | b"AVC1" | b"DAVC" | b"VSSH" | b"SMV2" | b"Q264" | b"V264" | b"GAVC"
        | b"UMSV" | b"TSHD" => Codec::Avc,
        b"HEVC" | b"H265" | b"X265" | b"HVC1" | b"HEV1" => Codec::Hevc,
        b"VVC1" | b"H266" => Codec::Vvc,
        b"MJPG" | b"JPEG" | b"AVRN" | b"LJPG" | b"DMB1" | b"IJPG" | b"JPGL" => Codec::Jpeg,
        b"MPG1" | b"MPG2" | b"MPEG" => Codec::Mpeg,
        [1..=2, 0, 0, 0x10] => Codec::Mpeg,

        _ => raw_or_web(upper),
    };
    Some((codec, f.get(40..).unwrap_or_default().to_vec()))
}
fn raw_or_web(upper: [u8; 4]) -> Codec {
    match &upper {
        b"VP60" | b"VP61" | b"VP62" => Codec::Vp6(Form::Upturned),
        b"VP6F" | b"FLV4" => Codec::Vp6(Form::Flash),
        b"VP6A" => Codec::Vp6(Form::Alpha),
        b"VP80" => Codec::Vp8,
        b"VP90" => Codec::Vp9,
        b"AV01" => Codec::Av1,
        b"WVC1" | b"WMV3" => Codec::Vc1,
        b"I420" | b"IYUV" | b"YV12" | b"YUY2" | b"UYVY" | b"YUYV" | b"NV12" | b"Y800" | b"GREY"
        | b"HDYC" | b"Y42T" | b"YV16" | b"YVYU" | b"NV21" | b"Y422" | b"V210" | b"UYNV"
        | b"YUNV" | b"Y42B" | b"I422" | b"422P" | b"YV24" | b"I444" | b"444P" | b"Y41B"
        | b"P010" | b"P210" | b"Y8  " => Codec::Raw(upper),

        [0 | 3, 0, 0, 0] | b"DIB " | b"RGB " | b"RAW " => Codec::Raw([0; 4]),
        _ => mpeg4_or_capture(upper),
    }
}

const PART2_TAGS: &[[u8; 4]] = &[
    *b"XVID",
    *b"DIVX",
    *b"DX50",
    *b"FMP4",
    *b"MP4V",
    *b"MP4S",
    *b"3IV2",
    *b"RMP4",
    *b"M4S2",
    *b"XVIX",
    *b"UMP4",
    *b"SIPP",
    *b"ZMP4",
    *b"SMP4",
    *b"SEDG",
    *b"DM4V",
    *b"DIGI",
    *b"INMC",
    *b"BLZ0",
    *b"DXGM",
    *b"EPHV",
    *b"EM4A",
    *b"M4CC",
    *b"MVXM",
    *b"PM4V",
    *b"NDIG",
    *b"FFDS",
    *b"FVFW",
    *b"WAWV",
    *b"DYM4",
    *b"FMVD",
    *b"HDX4",
    *b"LMP4",
    *b"VSPX",
    *b"WV1F",
    [4, 0, 0, 0],
];
fn mpeg4_or_capture(upper: [u8; 4]) -> Codec {
    if PART2_TAGS.contains(&upper) {
        return Codec::Mpeg4(Flavour::Mpeg4(upper));
    }
    match &upper {
        b"H263" | b"S263" | b"U263" | b"M263" | b"L263" | b"LSVX" | b"T263" | b"VX1K" | b"ZYGO"
        | b"ILVR" | b"X263" => Codec::Mpeg4(Flavour::H263(upper)),
        b"I263" => Codec::Mpeg4(Flavour::Intel),
        b"FLV1" => Codec::Mpeg4(Flavour::Flash),
        b"MPG4" | b"MP41" => Codec::Mpeg4(Flavour::Microsoft(1)),
        b"MP42" | b"DIV2" => Codec::Mpeg4(Flavour::Microsoft(2)),
        b"MP43" | b"MPG3" | b"DIV3" | b"DIV4" | b"DIV5" | b"DIV6" | b"DVX1" | b"DVX3" | b"AP41"
        | b"AP40" | b"COL0" | b"COL1" => Codec::Mpeg4(Flavour::Microsoft(3)),

        b"WMV1" => Codec::Mpeg4(Flavour::Microsoft(4)),
        b"WMV2" => Codec::Mpeg4(Flavour::Microsoft(5)),
        _ => capture(upper),
    }
}
fn capture(upper: [u8; 4]) -> Codec {
    let name = |s: &str| Codec::Other(s.into());
    match &upper {
        b"HFYU" | b"FFVH" => Codec::Huff,
        b"FFV1" => Codec::Ffv1,
        b"ULRG" | b"ULRA" | b"ULY0" | b"ULY2" | b"ULY4" | b"ULH0" | b"ULH2" => name("Ut Video"),
        b"DVSD" | b"DVCP" | b"DV25" | b"DV50" | b"DVHD" | b"DVH1" | b"DVC " | b"DVCS" | b"DVIS"
        | b"CDVC" | b"CDVH" | b"CDV5" | b"PDVC" | b"SL25" | b"AVD1" | b"DVPP" => Codec::Dv,
        b"DVSL" | b"SLDV" => name("DV with long play compression"),
        b"AVDN" | b"AVDH" => Codec::Dnx,

        _ => legacy(upper),
    }
}
fn legacy(upper: [u8; 4]) -> Codec {
    let name = |s: &str| Codec::Other(s.into());
    match &upper {
        b"CVID" => name("Cinepak"),
        b"IV31" | b"IV32" | b"IV41" | b"IV50" => name("Indeo"),
        b"MSVC" | b"CRAM" | b"WHAM" => name("Microsoft Video 1"),
        b"MRLE" | [1..=2, 0, 0, 0] => name("Microsoft RLE"),
        b"MAGY" | b"M8RG" | b"M8Y0" => name("MagicYUV"),
        b"LAGS" => name("Lagarith"),
        b"TSCC" | b"TSC2" => name("TechSmith"),
        b"THEO" => Codec::Theora,
        b"PNG1" | b"MPNG" => name("PNG"),
        _ => name("Unknown video"),
    }
}
/// Codec, private data and sample layout of a WAVE format.
pub fn sound(f: &[u8]) -> Option<(Codec, Vec<u8>, Option<pcm::Format>)> {
    // A plain PCM header may lack the length of its extension.
    let mut padded = f.to_vec();
    padded.resize(padded.len().max(18), 0);
    let format = wave_format(&padded)?;
    let tail = format.get(18..).unwrap_or_default().to_vec();

    let tag = short(&format, 0)?;
    if matches!(tag, 1 | 2 | 3 | 6 | 7 | 0x11) {
        return Some(match pcm::Format::wave(&padded) {
            Some(p) => (Codec::Pcm, tail, Some(p)),
            None => (Codec::Other("Unusual PCM".into()), tail, None),
        });
    }
    Some((audio_codec(tag), tail, None))
}
fn audio_codec(tag: usize) -> Codec {
    let name = |s: &str| Codec::Other(s.into());
    match tag {
        0x50 | 0x55 => Codec::Mpa,
        0x2000 => Codec::Dolby,
        0xff | 0x1600 | 0x706d | 0xa106 | 0x4143 => Codec::Aac,
        0xf1ac => Codec::Flac,
        0x6c61 => Codec::Alac,
        0x2001 => Codec::Dts,
        0x160..=0x163 | 10 => name("Windows Media Audio"),
        0x674f..=0x6771 => name("Vorbis in AVI"),
        _ => name("Unknown audio"),
    }
}
pub(super) fn guess(b: &[u8]) -> Option<Track> {
    if let Some(codec) = crate::camera::guess(b) {
        return Some(Track::new(codec, "recovered"));
    }
    if b.starts_with(&[0xff, 0xd8]) {
        return Some(Track::new(Codec::Jpeg, "recovered"));
    }
    if b.starts_with(&[0, 0, 1, 0xb3]) {
        return Some(Track::new(Codec::Mpeg, "recovered"));
    }
    // The code of a picture cannot begin a unit of the codecs below.
    if b.starts_with(&[0, 0, 1, 0xb6]) || b.starts_with(&[0, 0, 1]) && raw::is_part_2(b) {
        return Some(Track::new(
            Codec::Mpeg4(Flavour::Mpeg4([0; 4])),
            "recovered",
        ));
    }

    guess_nal(b)
}
fn guess_nal(b: &[u8]) -> Option<Track> {
    if b.starts_with(&[0, 0, 1]) || b.starts_with(&[0, 0, 0, 1]) {
        let codec = if raw::is_hevc(b) {
            Codec::Hevc
        } else if raw::is_vvc(b) {
            Codec::Vvc
        } else {
            Codec::Avc
        };
        return Some(Track::new(codec, "recovered"));
    }
    None
}
/// Shape of the pixels from the video properties.
fn shape(b: &[u8]) -> Option<f64> {
    let (h, w) = (short(b, 20)?, short(b, 22)?);
    let (cols, rows) = (le(b, 24)?, le(b, 28)?);
    (w * h * cols * rows > 0).then(|| (w * rows) as f64 / (h * cols) as f64)
}

fn timing(h: &[u8]) -> Option<State> {
    let mut s = State {
        scale: (le(h, 20)? as f64).max(1.),
        rate: (le(h, 24)? as f64).max(1.),
        start: 0.,
        size: le(h, 44)?,
        average: 0,
        units: 0,
        bytes: 0,
        length: le(h, 32)?,
        gaps: 0,
    };
    let start = le(h, 28)? as f64 * s.scale / s.rate;
    if start < 3600. {
        s.start = start
    }

    Some(s)
}
fn video_track(s: &mut State, f: &[u8], vprp: Option<&[u8]>) -> Option<Track> {
    let (codec, private) = picture(f)?;
    let four = String::from_utf8_lossy(f.get(16..20)?).replace('\0', "");
    let mut t = Track::new(codec, four);
    t.private = private;
    if matches!(t.codec, Codec::Raw(_)) {
        // Bit depth, row order and palette are needed for display.
        t.private = f.to_vec()
    }
    let height = le(f, 8)? as u32 as i32;
    t.size = [le(f, 4)?, height.unsigned_abs() as usize];
    t.shape = vprp.and_then(shape);
    t.bits = short(f, 14)?;
    t.fps = s.rate / s.scale;
    if !(0.01..=1000.).contains(&t.fps) {
        t.fps = 25.;
        (s.rate, s.scale) = (25., 1.)
    }

    Some(t)
}
fn audio_track(s: &mut State, f: &[u8]) -> Option<Track> {
    let (codec, private, format) = sound(f)?;
    let mut t = Track::new(codec, format!("{:#06x}", short(f, 0)?));
    t.private = private;
    t.pcm = format;
    t.channels = short(f, 2)?;
    t.rate = le(f, 4)?;
    t.bits = short(f, 14)?;
    s.average = le(f, 8)?;
    if t.pcm.is_some() || s.size == 1 && s.average == 0 {
        s.size = s.size.max(1);
        if let Some(p) = &t.pcm {
            s.average = p.stride * p.rate / p.unit.max(1)
        }
    }

    Some(t)
}
fn auxiliary_track(kind: &[u8]) -> Track {
    Track::new(
        Codec::Other(match kind {
            b"txts" => "Subtitles".into(),
            _ => "Data".into(),
        }),
        String::from_utf8_lossy(kind),
    )
}
pub(super) fn describe(b: &[u8]) -> Option<(Track, State)> {
    let find = |key: &[u8]| {
        crate::binary::chunks(b, false)
            .find(|c| c.0 == key)
            .map(|c| c.1)
    };
    let h = find(b"strh")?;
    let f = find(b"strf")?;

    let mut s = timing(h)?;
    let kind = h.get(..4)?;
    let mut t = match kind {
        b"vids" => video_track(&mut s, f, find(b"vprp"))?,
        // Frames of a tape with their sound.
        b"iavs" => {
            let mut t = Track::new(Codec::Dv, "iavs");
            t.fps = s.rate / s.scale;
            t
        }

        b"auds" => audio_track(&mut s, f)?,
        _ => auxiliary_track(kind),
    };
    if let Some(n) = find(b"strn") {
        t.name = String::from_utf8_lossy(n).trim_matches('\0').into()
    }
    Some((t, s))
}

#[test]
fn bitmap_tags_keep_their_private_data_conventions() {
    let header = |four: &[u8]| {
        let mut data = vec![0; 42];
        data[16..20].copy_from_slice(four);
        data[40..].copy_from_slice(&[11, 12]);
        picture(&data).unwrap()
    };
    let (codec, tail) = header(b"mpg4");
    assert!(matches!(codec, Codec::Mpeg4(Flavour::Microsoft(1))));
    assert_eq!(tail, [11, 12]);
    assert_eq!(header(b"APCH"), (Codec::Prores, b"apch".to_vec()));
    assert_eq!(header(b"vp31"), (Codec::Theora, b"VP3".to_vec()));
    assert!(picture(&[0; 19]).is_none());
}

#[test]
fn part_two_aliases_preserve_the_original_bitmap_tag() {
    assert_eq!(PART2_TAGS.len(), 36);
    for &tag in PART2_TAGS {
        assert!(matches!(raw_or_web(tag),Codec::Mpeg4(Flavour::Mpeg4(name)) if name==tag));
    }
}
