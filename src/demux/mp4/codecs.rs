//! Read ISO and QuickTime video and audio sample descriptions.
use super::*;
/// Codec and size from a description of pictures.
pub fn picture(name: &[u8], entry: &[u8]) -> Option<Track> {
    let extra = entry.get(78..).unwrap_or_default();
    let mut name = name;
    // Protected media keeps the original name in a description.
    if name == b"encv" {
        name = atom(extra, b"sinf").and_then(|s| atom(s, b"frma"))?;
        return Some(Track::new(
            Codec::Other(format!("Encrypted video ({})", text(name))),
            text(name),
        ));
    }
    let (codec, private) = video_codec(name, extra);
    let mut t = Track::new(codec, text(name));
    t.private = private.unwrap_or_default().to_vec();

    configure_picture(&mut t, name, entry, extra);
    // Without a configuration the packets carry their own parameters.
    t.size = [word(entry, 24).unwrap_or(0), word(entry, 26).unwrap_or(0)];
    t.bits = word(entry, 74).unwrap_or(0);
    if let Some(n) = entry.get(42..74) {
        let n = &n[1..][..(n[0] as usize).min(31)];
        t.name = text(n)
    }
    colors(&mut t, extra)?;
    Some(t)
}

fn configure_picture(t: &mut Track, name: &[u8], entry: &[u8], extra: &[u8]) {
    if let (Codec::Mpeg4(Flavour::Mpeg4(_)), Some((_, config))) = (&t.codec, esds(extra)) {
        t.private = config
    }
    if t.codec == Codec::Avc && t.private.is_empty() && name.starts_with(b"ai") {
        // AVC-Intra of class 50 or 100 without its parameter sets.
        let class = if name[2] == b'5' { 50 } else { 100 };
        let fields = matches!(name[3], b'5' | b'6');
        t.private = mxf::intra(class, word(entry, 26).unwrap_or(0), fields)
    }
}
fn colors(t: &mut Track, extra: &[u8]) -> Option<()> {
    if let Some(c) = atom(extra, b"colr")
        && matches!(c.get(..4), Some(b"nclx" | b"nclc"))
        && c.len() >= 10
    {
        t.signal = Some(Signal {
            primaries: word(c, 4)?,
            transfer: word(c, 6)?,
            matrix: word(c, 8)?,
            full: c.get(10).is_some_and(|v| v & 128 != 0),
        })
    }
    if let Some(p) = atom(extra, b"pasp")
        && let (Some(a), Some(b)) = (be(p, 0), be(p, 4))
        && a > 0
        && b > 0
    {
        t.shape = Some(a as f64 / b as f64)
    }
    if let Some(range) = atom(extra, b"ACLR").and_then(|c| be(c, 8)) {
        // Avid only tells whether black and white are 0 and 255.
        t.signal.get_or_insert_default().full = range == 2
    }
    t.interlaced = atom(extra, b"fiel").and_then(|f| f.first()) == Some(&2);

    Some(())
}
fn video_codec<'a>(name: &'a [u8], extra: &'a [u8]) -> (Codec, Option<&'a [u8]>) {
    match name {
        b"avc1" | b"avc2" | b"avc3" | b"avc4" | b"dva1" | b"dvav" | b"ai5p" | b"ai5q" | b"ai52"
        | b"ai53" | b"ai55" | b"ai56" | b"ai1p" | b"ai1q" | b"ai12" | b"ai13" | b"ai15"
        | b"ai16" | b"xalg" => (Codec::Avc, atom(extra, b"avcC")),
        b"apcn" | b"apch" | b"apcs" | b"apco" | b"ap4h" | b"ap4x" => (Codec::Prores, Some(name)),
        b"AVdn" | b"AVdh" | b"AVDN" | b"AVDH" => (Codec::Dnx, None),
        b"dvh1" if atom(extra, b"hvcC").is_none() => (Codec::Dv, None),
        b"dvc " | b"dvcp" | b"dvcs" | b"dvpp" | b"dvlp" | b"dvl " | b"dv5n" | b"dv5p" | b"dvhq"
        | b"dvhp" | b"dvh2" | b"dvh3" | b"dvh4" | b"dvh5" | b"dvh6" | b"AVdv" | b"AVd1"
        | b"dvsd" | b"dv25" | b"dv50" | b"DV10" => (Codec::Dv, None),
        b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" | b"hvc2" => (Codec::Hevc, atom(extra, b"hvcC")),
        _ => web_codec(name, extra),
    }
}
fn web_codec<'a>(name: &'a [u8], extra: &'a [u8]) -> (Codec, Option<&'a [u8]>) {
    match name {
        b"VP6F" | b"FLV4" => (Codec::Vp6(Form::Flash), None),
        b"VP6A" => (Codec::Vp6(Form::Alpha), None),
        b"vvc1" | b"vvi1" => (Codec::Vvc, atom(extra, b"vvcC").and_then(|c| c.get(4..))),
        b"vp08" => (Codec::Vp8, None),
        b"vp09" => (Codec::Vp9, None),
        b"av01" | b"dav1" => (Codec::Av1, atom(extra, b"av1C").and_then(|c| c.get(4..))),
        b"jpeg" | b"mjpa" | b"mjpb" | b"mjpg" | b"MJPG" | b"AVDJ" | b"dmb1" => (Codec::Jpeg, None),
        _ => mpeg_codec(name, extra),
    }
}
fn mpeg_codec<'a>(name: &'a [u8], extra: &'a [u8]) -> (Codec, Option<&'a [u8]>) {
    match name {
        b"mp4v" => mp4v(extra),
        b"DIVX" | b"DX50" | b"XVID" | b"3IV2" | b"FMP4" => {
            (Codec::Mpeg4(Flavour::Mpeg4(name.try_into().unwrap())), None)
        }
        b"DIV3" | b"3IVD" => (Codec::Mpeg4(Flavour::Microsoft(3)), None),
        b"s263" | b"h263" | b"H263" => (Codec::Mpeg4(Flavour::H263(*b"S263")), None),
        b"mp2v" | b"mpg2" | b"mp1v" | b"m2v1" | b"mx5n" | b"mx5p" | b"mx4n" | b"mx4p" | b"mx3n"
        | b"mx3p" => (Codec::Mpeg, None),
        _ if name.starts_with(b"xdv") || name.starts_with(b"xd5") || name.starts_with(b"hdv") => {
            (Codec::Mpeg, None)
        }
        _ => raw_codec(name, extra),
    }
}

fn mp4v(extra: &[u8]) -> (Codec, Option<&[u8]>) {
    match esds(extra) {
        Some((0x60..=0x65 | 0x6a, _)) => (Codec::Mpeg, None),
        Some((0x6c, _)) => (Codec::Jpeg, None),
        Some((0x6e, _)) => (Codec::Other("PNG".into()), None),
        _ => (Codec::Mpeg4(Flavour::Mpeg4(*b"MP4V")), None),
    }
}
fn raw_codec<'a>(name: &'a [u8], extra: &'a [u8]) -> (Codec, Option<&'a [u8]>) {
    match name {
        b"vc-1" => (Codec::Vc1, atom(extra, b"dvc1").and_then(|c| c.get(7..))),
        b"2vuy" | b"UYVY" | b"yuv2" | b"yuvs" | b"YUY2" | b"yv12" | b"YV12" | b"I420" | b"j420"
        | b"v210" => (Codec::Raw(name.try_into().unwrap()), None),
        b"FFV1" => (Codec::Ffv1, atom(extra, b"glbl")),
        b"HFYU" | b"FFVH" => (Codec::Huff, atom(extra, b"glbl")),
        b"raw " => (Codec::Raw(*b"raw "), None),

        _ => (Codec::Other(video_title(name).into()), None),
    }
}
fn video_title(name: &[u8]) -> &'static str {
    match name {
        b"aprn" | b"aprh" => "Apple ProRes RAW",
        b"SVQ1" | b"SVQ3" => "Sorenson Video",
        b"cvid" => "Cinepak",
        b"rle " => "QuickTime Animation",
        b"png " => "PNG",
        b"vvc1" | b"vvi1" => "H.266 / VVC",
        b"CFHD" => "GoPro CineForm",
        b"mp4a" => "Audio",
        _ => "Unknown video",
    }
}
fn descriptor(data: &[u8], tag: u8) -> Option<&[u8]> {
    if *data.first()? != tag {
        return None;
    }
    let mut len = 0;
    for i in 1..=4 {
        let v = *data.get(i)?;
        len = len * 128 + (v & 127) as usize;
        if v & 128 == 0 {
            return data.get(i + 1..data.len().min(i + 1 + len));
        }
    }
    None
}
/// Object type and decoder configuration of an elementary stream descriptor.
fn esds(extra: &[u8]) -> Option<(u8, Vec<u8>)> {
    let es = descriptor(atom(extra, b"esds")?.get(4..)?, 3)?;
    let flags = *es.get(2)?;
    let mut at = 3;
    if flags & 128 != 0 {
        at += 2
    }
    if flags & 64 != 0 {
        at += 1 + *es.get(at)? as usize
    }
    if flags & 32 != 0 {
        at += 2
    }
    let dec = descriptor(es.get(at..)?, 4)?;
    let private = dec.get(13..).and_then(|d| descriptor(d, 5));
    Some((*dec.first()?, private.unwrap_or_default().to_vec()))
}
struct Audio<'a> {
    channels: usize,
    bits: usize,
    rate: usize,
    flags: Option<usize>,
    wave: Option<&'a [u8]>,
    is_little: bool,
}
impl<'a> Audio<'a> {
    fn read(entry: &'a [u8]) -> Option<(Self, &'a [u8])> {
        let version = word(entry, 8)?;
        let mut channels = word(entry, 16)?;
        let mut bits = word(entry, 18)?;
        let mut rate = be(entry, 24)? >> 16;
        let mut flags = None;
        let extra = match version {
            1 => 44,
            2 => {
                rate = f64::from_bits(long(entry, 32)?) as usize;
                channels = be(entry, 40)?;
                bits = be(entry, 48)?;
                flags = Some(be(entry, 52)?);
                64
            }
            _ => 28,
        };

        let mut spec = Self {
            channels,
            bits,
            rate,
            flags,
            wave: None,
            is_little: false,
        };
        let extra = spec.config(entry.get(extra..).unwrap_or_default());
        Some((spec, extra))
    }
    fn config(&mut self, mut extra: &'a [u8]) -> &'a [u8] {
        // QuickTime wraps decoder information once more.
        let wave = atom(extra, b"wave");
        let little = |b: Option<&[u8]>| {
            b.and_then(|b| atom(b, b"enda"))
                .is_some_and(|e| e.ends_with(&[1]))
        };
        self.is_little = little(wave) || little(Some(extra));
        if let Some(w) = wave
            && (atom(w, b"esds").is_some() || atom(w, b"alac").is_some())
        {
            extra = w
        }

        self.wave = wave;
        extra
    }
    fn opus(t: &mut Track, extra: &[u8]) -> Option<Codec> {
        let d = atom(extra, b"dOps")?;
        // The same fields as an Ogg header, but big endian.
        let mut head = b"OpusHead\x01".to_vec();
        head.push(*d.get(1)?);
        for r in [2..4, 4..8, 8..10] {
            head.extend(d.get(r)?.iter().rev())
        }
        head.extend(d.get(10..)?);
        t.private = head;

        Some(Codec::Opus)
    }
    fn codec(&self, t: &mut Track, name: &[u8], extra: &[u8]) -> Option<Codec> {
        Some(match name {
            b"mp4a" => mpeg_audio(t, extra),
            b".mp3" | b"mp3 " | b".mp2" | b".mp1" => Codec::Mpa,
            b"ac-3" | b"sac3" | b"ec-3" => Codec::Dolby,

            b"Opus" => Self::opus(t, extra)?,
            b"fLaC" => {
                t.private = atom(extra, b"dfLa")?.get(8..)?.to_vec();
                Codec::Flac
            }
            b"alac" => {
                t.private = atom(extra, b"alac")?.to_vec();
                Codec::Alac
            }
            b"dtsc" | b"dtsh" | b"dtsl" | b"dtse" | b"DTS " => Codec::Dts,

            _ => self.other_audio(t, name, extra)?,
        })
    }
    fn other_audio(&self, t: &mut Track, name: &[u8], extra: &[u8]) -> Option<Codec> {
        Some(match name {
            b"mlpa" => Codec::Other("Dolby TrueHD".into()),
            b"samr" | b"sawb" => Codec::Other("AMR".into()),
            b"QDM2" | b"QDMC" => Codec::Other("QDesign Music".into()),

            _ => self.samples(t, name, extra)?,
        })
    }

    fn quicktime_pcm(&self, name: &[u8]) -> Option<(usize, usize, bool)> {
        let (bits, is_little) = (self.bits, self.is_little);
        Some(match name {
            b"twos" => (1, bits, true),
            b"sowt" => (1, bits, false),
            b"raw " | b"NONE" if bits == 8 => {
                // Unsigned bytes are what little-endian 8 bit means.
                (1, 8, false)
            }
            b"raw " | b"NONE" => (1, bits, true),
            b"in24" => (1, 24, !is_little),
            b"in32" => (1, 32, !is_little),
            b"fl32" => (3, 32, !is_little),
            b"fl64" => (3, 64, !is_little),

            _ => return None,
        })
    }
    fn samples(&self, t: &mut Track, name: &[u8], extra: &[u8]) -> Option<Codec> {
        let (rate, channels) = (self.rate, self.channels);
        let mut pcm = |tag, bits: usize, big| {
            t.pcm = pcm::Encoding::new(bits, tag, big).format(rate, mix::wave_order(channels));
            Codec::Pcm
        };
        if let Some((tag, bits, big)) = self.quicktime_pcm(name) {
            return Some(pcm(tag, bits, big));
        }
        Some(match name {
            b"ulaw" => pcm(7, 8, true),
            b"alaw" => pcm(6, 8, true),
            b"lpcm" => {
                let f = self.flags.unwrap_or(12);
                pcm(if f & 1 != 0 { 3 } else { 1 }, self.bits, f & 2 != 0)
            }
            // ISO 23003-5 states size and byte order in a box of its own.
            b"ipcm" | b"fpcm" => {
                let c = atom(extra, b"pcmC")?;
                let kind = if name == b"fpcm" { 3 } else { 1 };
                pcm(kind, *c.get(5)? as usize, *c.get(4)? & 1 == 0)
            }
            b"ima4" => {
                t.pcm = pcm::Format::quicktime(rate, mix::wave_order(channels));
                Codec::Pcm
            }
            _ => wave_codec(t, name, self.wave),
        })
    }
}
fn mpeg_audio(t: &mut Track, extra: &[u8]) -> Codec {
    match esds(extra) {
        Some((0x40 | 0x66..=0x68, config)) => {
            t.private = config;
            Codec::Aac
        }
        Some((0x69 | 0x6b, _)) => Codec::Mpa,
        Some((0xa5 | 0xa6, _)) => Codec::Dolby,
        Some((0xa9..=0xac, _)) => Codec::Dts,
        Some((0xdd, _)) => Codec::Other("Vorbis in MP4".into()),
        _ => Codec::Other("MPEG-4 audio".into()),
    }
}
fn wave_codec(t: &mut Track, name: &[u8], wave: Option<&[u8]>) -> Codec {
    // QuickTime names a WAVE format by its tag.
    let tag = if name.starts_with(b"ms") || name.starts_with(&[0, 0]) {
        word(name, 2)
    } else {
        None
    };
    match (tag, wave.and_then(|w| atom(w, name))) {
        (Some(0x55 | 0x50), _) => Codec::Mpa,
        (Some(0x2000), _) => Codec::Dolby,
        (Some(0x2001), _) => Codec::Dts,
        (Some(_), Some(f)) => {
            t.pcm = wave_format(f).and_then(|_| pcm::Format::wave(f));
            Codec::Pcm
        }
        _ => Codec::Other("Unknown audio".into()),
    }
}
pub(super) fn sound(name: &[u8], entry: &[u8]) -> Option<Track> {
    let (spec, extra) = Audio::read(entry)?;

    if name == b"enca" {
        let name = atom(extra, b"sinf").and_then(|s| atom(s, b"frma"))?;
        return Some(Track::new(
            Codec::Other(format!("Encrypted audio ({})", text(name))),
            text(name),
        ));
    }
    let mut t = Track::new(Codec::Pcm, text(name));
    t.codec = spec.codec(&mut t, name, extra)?;
    if t.codec == Codec::Pcm && t.pcm.is_none() {
        t.codec = Codec::Other("Unusual PCM".into())
    }
    t.rate = spec.rate;
    t.channels = spec.channels;
    t.bits = if t.codec == Codec::Pcm { spec.bits } else { 0 };
    Some(t)
}
