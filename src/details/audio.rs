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

struct Format {
    name: String,
    profile: String,
    rate: usize,
    channels: String,
}
/// Name, profile, rate and channels of a sound stream.
pub(super) fn sound(t: &Track, first: &[u8], output: usize) -> (String, String, usize, String) {
    let mut info = Format {
        name: t.codec.name().to_string(),
        profile: String::new(),
        rate: t.rate,
        channels: speakers(t.channels),
    };
    match t.codec {
        Codec::Aac => info.aac(t, first, output),
        Codec::Mpa => info.mpeg(first),
        Codec::Dolby => info.dolby(first),
        Codec::Dts => info.dts(first),
        Codec::Opus | Codec::Vorbis => info.ogg(t),
        Codec::Flac | Codec::Alac => info.lossless(t),
        Codec::Pcm if t.bits > 0 => info.profile = format!("{} bits", t.bits),
        _ => (),
    }
    (info.name, info.profile, info.rate, info.channels)
}

impl Format {
    fn aac(&mut self, t: &Track, first: &[u8], output: usize) {
        let kind = self.audio_object(t, first);
        self.profile = match kind {
            1 => "Main",
            5 => "High Efficiency (SBR)",
            29 => "High Efficiency v2 (SBR and parametric stereo)",
            2 if output == self.rate * 2 => "High Efficiency (SBR)",
            2 => "Low Complexity",
            4 => "Long Term Prediction",
            23 => "Low Delay",
            39 => "Enhanced Low Delay",
            _ => "",
        }
        .into()
    }
    fn audio_object(&mut self, t: &Track, first: &[u8]) -> usize {
        let mut kind = 2;
        if let Some((i, n, ..)) = aac::header(first) {
            kind = (first[2] >> 6) as usize + 1;
            self.rate = aac::RATES[i];
            if n > 0 {
                self.channels = speakers([0, 1, 2, 3, 4, 5, 6, 8][n])
            }
        } else if let [a, b, ..] = t.private[..] {
            kind = (a >> 3) as usize;
            if kind == 31 {
                kind = 32 + ((a & 7) << 3 | b >> 5) as usize
            } else if let Some(r) = aac::RATES.get(((a & 7) << 1 | b >> 7) as usize) {
                self.rate = *r;
                let n = (b >> 3 & 15) as usize;
                if (1..8).contains(&n) {
                    self.channels = speakers([0, 1, 2, 3, 4, 5, 6, 8][n])
                }
            }
        }
        kind
    }

    fn mpeg(&mut self, first: &[u8]) {
        if let [255, b, _, d, ..] = *first {
            let version = ["2.5", "", "2", "1"][(b >> 3 & 3) as usize];
            let layer = 4 - (b >> 1 & 3);
            self.name = format!("MPEG-{version} audio layer {}", "I".repeat(layer as usize));
            if layer == 3 {
                self.name = format!("MP3 ({})", self.name)
            }
            self.channels = speakers(if d >> 6 == 3 { 1 } else { 2 })
        }
    }

    fn dolby(&mut self, first: &[u8]) {
        if let Some((r, _)) = ac3::header(first)
            && let [_, _, _, _, e, f, g, ..] = *first
        {
            self.rate = r;
            let (mode, low) = if f >> 3 > 10 {
                self.name = "Dolby Digital Plus (E-AC-3)".into();
                (e >> 1 & 7, e & 1)
            } else {
                self.name = "Dolby Digital (AC-3)".into();
                let mode = g >> 5;
                let skip = 2
                    * (u8::from(mode & 1 != 0 && mode != 1)
                        + u8::from(mode & 4 != 0)
                        + u8::from(mode == 2));
                (mode, g >> (4 - skip) & 1)
            };
            let n = [2, 1, 2, 3, 3, 4, 4, 5][mode as usize];
            self.channels = if low != 0 {
                format!("{n}.1")
            } else {
                speakers(n)
            }
        }
    }

    fn dts(&mut self, first: &[u8]) {
        if let Some(a) = dts::about(first) {
            self.name = a.name.into();
            self.rate = a.rate;
            self.channels = if a.low && a.channels > 1 {
                format!("{}.1", a.channels - 1)
            } else {
                speakers(a.channels)
            };
            if a.depth > 0 {
                self.profile = format!("{} bits", a.depth)
            }
        }
    }

    fn ogg(&mut self, t: &Track) {
        match t.codec {
            Codec::Opus => {
                self.rate = 48000;
                if let Some(&n) = t.private.get(9).filter(|_| t.private.starts_with(b"Opus")) {
                    self.channels = speakers(n as usize)
                }
            }
            Codec::Vorbis => {
                if let Some(i) = t.private.windows(7).position(|w| w == b"\x01vorbis") {
                    if let Some(&n) = t.private.get(i + 11) {
                        self.channels = speakers(n as usize)
                    }
                    self.rate = le(&t.private, i + 12).unwrap_or(self.rate)
                }
            }
            _ => (),
        }
    }
    fn lossless(&mut self, t: &Track) {
        match t.codec {
            Codec::Flac => {
                if let Some(b) = t.private.get(10..14) {
                    self.rate = (demux::number(b) >> 12) as usize;
                    self.channels = speakers((b[2] >> 1 & 7) as usize + 1);
                    let bits = (b[2] & 1) << 4 | b[3] >> 4;
                    self.profile = format!("{} bits", bits + 1)
                }
            }
            Codec::Alac => {
                if let Some(d) = alac::Info::new(&t.private) {
                    self.rate = d.rate;
                    self.channels = speakers(d.channels);
                    self.profile = format!("{} bits", d.depth())
                }
            }
            _ => (),
        }
    }
}
#[test]
fn aac_sbr_uses_output_rate_without_overwriting_source_rate() {
    let mut t = Track::new(Codec::Aac, "");
    t.private = vec![0x12, 0x10];
    let (_, profile, rate, channels) = sound(&t, &[], 88200);
    assert_eq!(profile, "High Efficiency (SBR)");
    assert_eq!(rate, 44100);
    assert_eq!(channels, "Stereo");
    assert_eq!(sound(&t, &[], 44100).1, "Low Complexity");
}
