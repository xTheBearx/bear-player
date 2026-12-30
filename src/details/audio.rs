//! Describe audio formats, sample rates and speaker layouts.

use super::*;

pub(super) fn speakers(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => "Mono".into(),
        2 => "Stereo".into(),
        6 => "5.1".into(),
        7 => "6.1".into(),
        8 => "7.1".into(),
        n => format!("{n} channels"),
    }
}
/// Name, profile, rate and channels of a sound stream.
pub(super) fn sound(t: &Track, first: &[u8], output: usize) -> (String, String, usize, String) {
    let mut name = t.codec.name().to_string();
    let mut profile = String::new();
    let (mut rate, mut channels) = (t.rate, speakers(t.channels));
    match t.codec {
        Codec::Aac => {
            let mut kind = 2;
            if let Some((i, n, ..)) = aac::header(first) {
                kind = (first[2] >> 6) as usize + 1;
                rate = aac::RATES[i];
                if n > 0 {
                    channels = speakers([0, 1, 2, 3, 4, 5, 6, 8][n])
                }
            } else if let [a, b, ..] = t.private[..] {
                kind = (a >> 3) as usize;
                if kind == 31 {
                    kind = 32 + ((a & 7) << 3 | b >> 5) as usize
                } else if let Some(r) = aac::RATES.get(((a & 7) << 1 | b >> 7) as usize) {
                    rate = *r;
                    let n = (b >> 3 & 15) as usize;
                    if (1..8).contains(&n) {
                        channels = speakers([0, 1, 2, 3, 4, 5, 6, 8][n])
                    }
                }
            }
            profile = match kind {
                1 => "Main",
                5 => "High Efficiency (SBR)",
                29 => "High Efficiency v2 (SBR and parametric stereo)",
                2 if output == rate * 2 => "High Efficiency (SBR)",
                2 => "Low Complexity",
                4 => "Long Term Prediction",
                23 => "Low Delay",
                39 => "Enhanced Low Delay",
                _ => "",
            }
            .into()
        }
        Codec::Mpa => {
            if let [255, b, _, d, ..] = *first {
                let version = ["2.5", "", "2", "1"][(b >> 3 & 3) as usize];
                let layer = 4 - (b >> 1 & 3);
                name = format!("MPEG-{version} audio layer {}", "I".repeat(layer as usize));
                if layer == 3 {
                    name = format!("MP3 ({name})")
                }
                channels = speakers(if d >> 6 == 3 { 1 } else { 2 })
            }
        }
        Codec::Dolby => {
            if let Some((r, _)) = ac3::header(first)
                && let [_, _, _, _, e, f, g, ..] = *first
            {
                rate = r;
                let (mode, low) = if f >> 3 > 10 {
                    name = "Dolby Digital Plus (E-AC-3)".into();
                    (e >> 1 & 7, e & 1)
                } else {
                    name = "Dolby Digital (AC-3)".into();
                    let mode = g >> 5;
                    let skip = 2
                        * (u8::from(mode & 1 != 0 && mode != 1)
                            + u8::from(mode & 4 != 0)
                            + u8::from(mode == 2));
                    (mode, g >> (4 - skip) & 1)
                };
                let n = [2, 1, 2, 3, 3, 4, 4, 5][mode as usize];
                channels = if low != 0 {
                    format!("{n}.1")
                } else {
                    speakers(n)
                }
            }
        }
        Codec::Dts => {
            if let Some(a) = dts::about(first) {
                name = a.name.into();
                rate = a.rate;
                channels = if a.low && a.channels > 1 {
                    format!("{}.1", a.channels - 1)
                } else {
                    speakers(a.channels)
                };
                if a.depth > 0 {
                    profile = format!("{} bits", a.depth)
                }
            }
        }
        Codec::Opus => {
            rate = 48000;
            if let Some(&n) = t.private.get(9).filter(|_| t.private.starts_with(b"Opus")) {
                channels = speakers(n as usize)
            }
        }
        Codec::Vorbis => {
            if let Some(i) = t.private.windows(7).position(|w| w == b"\x01vorbis") {
                if let Some(&n) = t.private.get(i + 11) {
                    channels = speakers(n as usize)
                }
                rate = le(&t.private, i + 12).unwrap_or(rate)
            }
        }
        Codec::Flac => {
            if let Some(b) = t.private.get(10..14) {
                rate = (demux::number(b) >> 12) as usize;
                channels = speakers((b[2] >> 1 & 7) as usize + 1);
                let bits = (b[2] & 1) << 4 | b[3] >> 4;
                profile = format!("{} bits", bits + 1)
            }
        }
        Codec::Alac => {
            if let Some(d) = alac::Info::new(&t.private) {
                rate = d.rate;
                channels = speakers(d.channels);
                profile = format!("{} bits", d.depth())
            }
        }
        _ => (),
    }
    if t.codec == Codec::Pcm && t.bits > 0 {
        profile = format!("{} bits", t.bits)
    }
    (name, profile, rate, channels)
}
