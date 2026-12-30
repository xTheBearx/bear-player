//! Describe media outside the demuxer including pictures and elementary streams.

use super::*;

/// Files that are not opened through a container.
pub(super) fn loose(out: &mut Details, input: &mut Input, m: Option<&Media>) {
    let b = input.peek(0, 1 << 18).to_vec();
    let mut tags = vec![];
    let rate = m.map_or(0, |m| m.rate as usize);
    let start = id3(&b, &mut tags).unwrap_or(0);
    let body = if start < b.len() {
        b[start..].to_vec()
    } else {
        input.peek(start as u64, 1 << 16).to_vec()
    };

    let mut info = Standalone {
        kind: "Audio",
        encoder_name: None,
        channels: String::new(),
        rate,
        tags,
    };
    let (format, codec) = info.inspect(&body, out, m);
    let Standalone {
        kind,
        encoder_name,
        channels,
        rate,
        tags,
    } = info;
    let duration = m.map_or(0., Media::duration);
    let s = out.sections.first_mut().unwrap();
    s.row("Container", format);
    if duration > 0. && kind != "Picture" {
        s.row("Duration", clock(duration));
        s.row("Overall bit rate", pace(input.len as f64 * 8. / duration));
    }
    if !codec.is_empty() {
        let s = out.section(kind);
        s.row("Codec", codec.clone());
        s.row("Channels", channels.clone());
        if kind == "Audio" && rate > 0 {
            s.row("Sample rate", format!("{} kHz", trim(rate as f64 / 1000.)));
        }
        if let Some(m) = m.filter(|m| m.w > 0) {
            s.row("Picture size", format!("{} × {}", m.w, m.h));
            if kind == "Video" {
                s.row("Frame rate", format!("{} fps", trim(m.fps)));
            }
            if let Some((depth, chroma, _)) = m.native {
                s.row("Samples", format!("{depth} bit {}", samples(chroma)));
            }
        }
        if let Some(name) = signature(&body[..body.len().min(1 << 14)]) {
            encoder(s, &name)
        }
        if let Some(name) = encoder_name {
            s.row("Encoder", String::from_utf8_lossy(name));
        }
        out.summary = vec![codec, channels];
        if let Some(m) = m.filter(|m| m.w > 0) {
            out.summary.push(format!("{} × {}", m.w, m.h))
        }
        out.summary.retain(|v| !v.is_empty())
    }
    if !tags.is_empty() {
        let s = out.section("Tags");
        for (name, value) in tags {
            s.row(&name, value);
        }
    }
}

struct Standalone<'a> {
    kind: &'static str,
    encoder_name: Option<&'a [u8]>,
    channels: String,
    rate: usize,
    tags: Vec<(String, String)>,
}

impl<'a> Standalone<'a> {
    fn inspect(
        &mut self,
        body: &'a [u8],
        out: &mut Details,
        m: Option<&Media>,
    ) -> (&'static str, String) {
        match body {
            h if h.starts_with(b"fLaC") => self.flac(body),
            h if h.starts_with(b"OggS") => self.ogg(body),
            h if h.starts_with(b"RIFF") || h.starts_with(b"RF64") => {
                let (name, more, rate) = wave(body).unwrap_or_default();
                self.tags.extend(more);
                self.rate = self.rate.max(rate);
                ("WAVE", name)
            }
            h if h.starts_with(b"FORM") => ("AIFF", "PCM".into()),
            [0x30, 0x26, 0xb2, 0x75, ..] => self.asf(body, out, m),
            h if h.starts_with(b"YUV4MPEG2") => {
                self.kind = "Video";
                ("YUV4MPEG2", "Uncompressed".into())
            }
            _ if aac::header(body).is_some() => ("ADTS", self.frame(Codec::Aac, body)),
            _ if ac3::header(body).is_some() => ("Sound stream", self.frame(Codec::Dolby, body)),
            _ if crate::mp3::header(body).is_some() || crate::mp2::header(body).is_some() => {
                ("MPEG audio", self.frame(Codec::Mpa, body))
            }
            _ => self.picture(body),
        }
    }

    fn picture(&mut self, body: &'a [u8]) -> (&'static str, String) {
        match body {
            h if h.starts_with(b"\x89PNG") => {
                self.kind = "Picture";
                if let Some(i) = body.windows(9).position(|w| w == b"Software\0") {
                    self.encoder_name = body[i + 9..].split(|&c| c == 0 || c > 126).next()
                }
                ("PNG", "PNG".into())
            }
            [0xff, 0xd8, 0xff, ..] => {
                self.kind = "Picture";
                ("JPEG", "JPEG".into())
            }
            h if h.starts_with(b"GIF8") => {
                self.kind = "Picture";
                ("GIF", "GIF".into())
            }
            h if h.starts_with(b"BM") => {
                self.kind = "Picture";
                ("BMP", "Uncompressed or run length".into())
            }

            _ => ("Unknown", String::new()),
        }
    }
    fn frame(&mut self, codec: Codec, b: &[u8]) -> String {
        let (name, profile, r, c) = sound(&Track::new(codec, ""), b, self.rate);
        self.channels = c;
        if r > 0 {
            self.rate = r
        }
        if profile.is_empty() {
            name
        } else {
            format!("{name}, {profile}")
        }
    }

    fn flac(&mut self, body: &[u8]) -> (&'static str, String) {
        let mut at = 4;
        while let Some(h) = body.get(at..at + 4) {
            let n = demux::number(&h[1..4]) as usize;
            if h[0] & 127 == 4 {
                comment(
                    body.get(at + 4..at + 4 + n).unwrap_or_default(),
                    &mut self.tags,
                );
            }
            at += 4 + n;
            if h[0] & 128 != 0 {
                break;
            }
        }
        let mut t = Track::new(Codec::Flac, "");
        t.private = body.get(8..42).unwrap_or_default().to_vec();
        let (name, profile, r, c) = sound(&t, &[], 0);
        (self.channels, self.rate) = (c, r);
        ("FLAC", format!("{name}, {profile}"))
    }
    fn ogg(&mut self, body: &[u8]) -> (&'static str, String) {
        let find = |key: &[u8]| body.windows(key.len()).position(|w| w == key);
        if let Some(i) = find(b"OpusTags") {
            comment(&body[i + 8..], &mut self.tags);
        } else if let Some(i) = find(b"\x03vorbis") {
            comment(&body[i + 7..], &mut self.tags);
        }
        let codec = if let Some(i) = find(b"OpusHead") {
            self.channels = speakers(*body.get(i + 9).unwrap_or(&0) as usize);
            "Opus"
        } else if let Some(i) = find(b"\x01vorbis") {
            self.channels = speakers(*body.get(i + 11).unwrap_or(&0) as usize);
            "Vorbis"
        } else if find(b"\x7fFLAC").is_some() {
            "FLAC"
        } else {
            "Unknown"
        };
        ("Ogg", codec.into())
    }
    fn asf(&mut self, body: &[u8], out: &mut Details, m: Option<&Media>) -> (&'static str, String) {
        let (codecs, more) = windows(body);
        self.tags.extend(more);
        for (k, name) in codecs {
            let s = out.section(if k == 1 { "Video" } else { "Audio" });
            s.row("Codec", name.clone());
            if let Some(m) = m {
                if k == 1 && m.w > 0 {
                    s.row("Picture size", format!("{} × {}", m.w, m.h));
                    s.row("Frame rate", format!("{} fps", trim(m.fps)));
                } else if k != 1 {
                    s.row(
                        "Sample rate",
                        format!("{} kHz", trim(m.rate as f64 / 1000.)),
                    );
                }
            }
            out.summary.push(name)
        }
        ("Windows Media (ASF)", String::new())
    }
}
