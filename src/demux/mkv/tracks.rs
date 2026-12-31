//! Read Matroska track entries and recover missing tracks by packet signature.
use super::*;
/// Shape of the pixels from the size the picture is to be shown at.
fn shape(video: &[u8], size: [usize; 2]) -> Option<f64> {
    let get = |id| element(video, id).and_then(uint).map(|v| v as f64);
    let cut = |a, b| get(a).unwrap_or(0.) + get(b).unwrap_or(0.);
    let w = size[0] as f64 - cut(0x54cc, 0x54dd);
    let h = size[1] as f64 - cut(0x54bb, 0x54aa);
    let (a, b) = match (get(0x54b0), get(0x54ba)) {
        (None, None) => return None,
        (a, b) => (a.unwrap_or(w), b.unwrap_or(h)),
    };
    // Unit 4 is unknown. All others give the ratio.
    (get(0x54b2) != Some(4.) && w > 0. && h > 0. && a > 0. && b > 0.).then_some(a / b * h / w)
}
fn value(b: &[u8], key: usize) -> usize {
    element(b, key).and_then(uint).unwrap_or(0) as usize
}

pub(super) fn describe(track: &[u8]) -> Option<(Track, State)> {
    let num = |key| element(track, key).and_then(uint);
    let name = string(element(track, 0x86)?);
    let private = element(track, 0x63a2).unwrap_or_default();
    let video = element(track, 0xe0).unwrap_or_default();
    let audio = element(track, 0xe1).unwrap_or_default();
    let mut config = Config {
        data: private.to_vec(),
        pcm: None,
    };
    let codec = config.codec(&name, private, video, audio)?;
    let Config { data, pcm } = config;
    let mut state = State {
        id: num(0xd7)? as usize,
        delay: num(0x56aa).unwrap_or(0) as f64 * 1e-9,
        step: num(0x23e383).unwrap_or(0) as f64 * 1e-9,
        ..State::default()
    };

    let (codec, prefix) = encoding(track, codec, &mut state);
    let mut t = Track::new(codec, name);
    t.prefix = prefix;
    picture(&mut t, video, state.step);
    sound(&mut t, audio, pcm);
    details(track, &mut t, &mut state, data);
    Some((t, state))
}
fn details(track: &[u8], t: &mut Track, state: &mut State, data: Vec<u8>) {
    let language = element(track, 0x22b59d)
        .or_else(|| element(track, 0x22b59c))
        .unwrap_or(b"eng");
    t.language = string(&language[..language.len().min(32)]);
    t.name = element(track, 0x536e).map(string).unwrap_or_default();
    if t.codec == Codec::Script {
        state.styles = text::styles(&String::from_utf8_lossy(&data))
    }
    t.private = data;
}

struct Config {
    data: Vec<u8>,
    pcm: Option<pcm::Format>,
}

impl Config {
    fn codec(&mut self, name: &str, private: &[u8], video: &[u8], audio: &[u8]) -> Option<Codec> {
        Some(match name {
            "V_UNCOMPRESSED" => Codec::Raw(element(video, 0x2eb524)?.try_into().ok()?),
            "V_AV1" => {
                self.data = private.get(4..).unwrap_or_default().to_vec();
                Codec::Av1
            }
            "A_FLAC" => {
                self.data = private.get(8..).unwrap_or_default().to_vec();
                Codec::Flac
            }
            "V_MS/VFW/FOURCC" => {
                let (c, tail) = avi::picture(private)?;
                self.data = tail;
                c
            }
            "V_QUICKTIME" => self.quicktime(private),
            n if n.starts_with("V_") => video_codec(n),
            n => self.sound_or_text(n, private, audio)?,
        })
    }
    fn sound_or_text(&mut self, name: &str, private: &[u8], audio: &[u8]) -> Option<Codec> {
        Some(match name {
            "A_MS/ACM" => {
                let (c, tail, f) = avi::sound(private)?;
                self.data = tail;
                self.pcm = f;
                c
            }
            n if n.starts_with("A_AAC") => {
                if self.data.is_empty() {
                    // Old files name the profile and rate instead.
                    let rate = element(audio, 0xb5).and_then(float).unwrap_or(48000.) as usize;
                    let i = crate::aac::RATES.iter().position(|&r| r == rate)?;
                    let c = value(audio, 0x9f).max(1);
                    let profile = if n.contains("MAIN") { 1 } else { 2 };
                    self.data = vec![(profile << 3 | i >> 1) as u8, ((i & 1) << 7 | c << 3) as u8]
                }
                Codec::Aac
            }

            n if n.starts_with("A_") => audio_codec(n),
            n => other_codec(n),
        })
    }
    fn quicktime(&mut self, private: &[u8]) -> Codec {
        let entry = private.get(8..).unwrap_or_default();
        match private.get(4..8).and_then(|n| mp4::picture(n, entry)) {
            Some(t) => {
                self.data = t.private;
                t.codec
            }
            None => Codec::Other("QuickTime video".into()),
        }
    }
}
fn video_codec(name: &str) -> Codec {
    match name {
        "V_MPEG4/ISO/AVC" => Codec::Avc,
        "V_MPEGH/ISO/HEVC" => Codec::Hevc,
        "V_MPEGI/ISO/VVC" => Codec::Vvc,
        "V_VP8" => Codec::Vp8,
        "V_VP9" => Codec::Vp9,
        "V_MPEG1" | "V_MPEG2" => Codec::Mpeg,
        "V_MPEG4/ISO/SP" | "V_MPEG4/ISO/ASP" | "V_MPEG4/ISO/AP" => {
            Codec::Mpeg4(Flavour::Mpeg4([0; 4]))
        }
        "V_MPEG4/MS/V3" => Codec::Mpeg4(Flavour::Microsoft(3)),
        n => other_codec(n),
    }
}
fn audio_codec(name: &str) -> Codec {
    match name {
        "A_OPUS" => Codec::Opus,
        "A_VORBIS" => Codec::Vorbis,
        "A_ALAC" => Codec::Alac,
        "A_AC3" | "A_EAC3" | "A_AC3/BSID9" | "A_AC3/BSID10" => Codec::Dolby,
        n if n.starts_with("A_DTS") => Codec::Dts,
        "A_MPEG/L1" | "A_MPEG/L2" | "A_MPEG/L3" => Codec::Mpa,
        "A_PCM/INT/LIT" | "A_PCM/INT/BIG" | "A_PCM/FLOAT/IEEE" => Codec::Pcm,
        n => other_codec(n),
    }
}
fn other_codec(name: &str) -> Codec {
    match name {
        "V_MJPEG" => Codec::Jpeg,
        "V_THEORA" => Codec::Theora,
        "V_FFV1" => Codec::Ffv1,
        // The private data is the name of the flavour.
        "V_PRORES" => Codec::Prores,
        "S_TEXT/UTF8" | "S_TEXT/WEBVTT" | "D_WEBVTT/SUBTITLES" => Codec::Text,
        "S_TEXT/ASS" | "S_TEXT/SSA" | "S_ASS" | "S_SSA" => Codec::Script,
        n => unsupported(n),
    }
}
fn unsupported(n: &str) -> Codec {
    Codec::Other(
        (match n {
            "A_TRUEHD" => "Dolby TrueHD",
            "A_WAVPACK4" => "WavPack",
            "A_TTA1" => "TTA",
            "S_VOBSUB" => "DVD subtitles",
            "S_HDMV/PGS" => "Blu-ray subtitles",
            "S_DVBSUB" => "DVB subtitles",
            n => n,
        })
        .into(),
    )
}
fn encoding(track: &[u8], mut codec: Codec, state: &mut State) -> (Codec, Vec<u8>) {
    let mut prefix = vec![];
    for (_, e) in element(track, 0x6d80)
        .into_iter()
        .flat_map(|e| elements(e).filter(|x| x.0 == 0x6240))
    {
        if element(e, 0x5035).is_some() {
            codec = Codec::Other(format!("Encrypted ({})", codec.name()))
        } else if let Some(c) = element(e, 0x5034) {
            match element(c, 0x4254).and_then(uint).unwrap_or(0) {
                3 => prefix = element(c, 0x4255).unwrap_or_default().to_vec(),
                0 => state.zipped = true,
                _ => codec = Codec::Other("Unknown compression".into()),
            }
        }
    }
    if state.zipped && !codec.text() {
        codec = Codec::Other(format!("Compressed ({})", codec.name()))
    }

    (codec, prefix)
}
fn picture(t: &mut Track, video: &[u8], step: f64) {
    t.size = [value(video, 0xb0), value(video, 0xba)];
    t.interlaced = value(video, 0x9a) == 1;
    t.shape = shape(video, t.size);
    if step > 0. {
        t.fps = 1. / step
    }
    if let Some(c) = element(video, 0x55b0) {
        let matrix = element(c, 0x55b1).and_then(uint).unwrap_or(2) as usize;
        t.signal = Some(Signal {
            primaries: element(c, 0x55bb).and_then(uint).unwrap_or(2) as usize,
            transfer: element(c, 0x55ba).and_then(uint).unwrap_or(2) as usize,
            matrix,
            full: value(c, 0x55b9) == 2,
        })
    }
    if let Some(p) = element(video, 0x7670) {
        let roll = element(p, 0x7675).and_then(float).unwrap_or(0.);
        t.rotation = (-roll as i32).rem_euclid(360)
    }
}
fn sound(t: &mut Track, audio: &[u8], pcm: Option<pcm::Format>) {
    t.rate = element(audio, 0xb5).and_then(float).unwrap_or(8000.) as usize;
    t.channels = value(audio, 0x9f).max(1);
    t.bits = value(audio, 0x6264);
    if t.codec == Codec::Pcm {
        t.pcm = pcm.or_else(|| {
            let float = t.tag == "A_PCM/FLOAT/IEEE";
            let big = t.tag == "A_PCM/INT/BIG";
            let order = mix::wave_order(t.channels);
            pcm::Encoding::new(t.bits, if float { 3 } else { 1 }, big).format(t.rate, order)
        });
        if t.pcm.is_none() {
            t.codec = Codec::Other("Unusual PCM".into())
        }
    }
}
/// The descriptions in a track list that `parse` makes tracks of, by number.
pub fn entries(tracks: &[u8]) -> Vec<(usize, &[u8])> {
    let list = elements(tracks).filter(|x| x.0 == 0xae);
    list.filter_map(|(_, t)| Some((describe(t)?.1.id, t)))
        .collect()
}
fn guess_other(b: &[u8]) -> Option<Codec> {
    Some(if crate::ac3::header(b).is_some() {
        Codec::Dolby
    } else if crate::dts::sync(b).is_some() {
        Codec::Dts
    } else if crate::mp3::header(b).is_some() || crate::mp2::header(b).is_some() {
        Codec::Mpa
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Codec::Jpeg
    } else if matches!(b[0], 0xf8 | 0xfc) && b.len() < 1276 {
        // Full band packets of 20 ms, by far the most common kind.
        Codec::Opus
    } else if crate::flac::describe(b).is_some() {
        Codec::Flac
    } else {
        return None;
    })
}
/// Recognise a stream by its first packet when the track list is missing.
pub fn guess(b: &[u8]) -> Option<Track> {
    let codec = if b.starts_with(&[0x0a]) || b.starts_with(&[0x12, 0, 0x0a]) {
        Codec::Av1
    } else if b.get(3..6) == Some(&[0x9d, 1, 0x2a]) {
        Codec::Vp8
    } else if b.first()? >> 6 == 2 && b.windows(3).take(4).any(|w| w == [0x49, 0x83, 0x42]) {
        Codec::Vp9
    } else if let Some(codec) = crate::camera::guess(b) {
        codec
    } else if let Some(codec) = guess_other(b) {
        codec
    } else {
        return frames::parameters(b);
    };
    let mut t = Track::new(codec, "recovered");
    match t.codec {
        Codec::Opus => {
            t.private = b"OpusHead\x01\x02\0\0\x80\xbb\0\0\0\0\0".to_vec();
            (t.rate, t.channels) = (48000, 2)
        }
        Codec::Flac => {
            t.private = crate::flac::describe(b)?;
            t.rate = crate::flac::Info::new(&t.private)?.rate
        }
        _ => (),
    }
    Some(t)
}
