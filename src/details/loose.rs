//! Describe media outside the demuxer including pictures and elementary streams.

use super::*;

/// Files that are not opened through a container.
pub(super) fn loose(out: &mut Details, input: &mut Input, m: Option<&Media>) {
    let mut tags = vec![];
    let body = payload(input, &mut tags);
    let rate = m.map_or(0, |m| m.rate as usize);
    let mut info = Standalone {
        kind: "Audio",
        encoder_name: None,
        channels: String::new(),
        rate,
        tags,
    };
    let (format, codec) = info.inspect(&body, out, m);
    let duration = m.map_or(0., Media::duration);
    let file = out.sections.first_mut().unwrap();
    file.row("Container", format);
    if duration > 0. && info.kind != "Picture" {
        file.row("Duration", clock(duration));
        file.row("Overall bit rate", pace(input.len as f64 * 8. / duration));
    }
    if !codec.is_empty() {
        let section = out.section(info.kind);
        section.row("Codec", codec.clone());
        info.properties(section, &body, m);
        out.summary = summary(codec, info.channels, m);
    }
    add_tags(out, info.tags);
}

fn add_tags(out: &mut Details, tags: Vec<(String, String)>) {
    if tags.is_empty() {
        return;
    }
    let section = out.section("Tags");
    for (name, value) in tags {
        section.row(&name, value);
    }
}

fn payload(input: &mut Input, tags: &mut Vec<(String, String)>) -> Vec<u8> {
    let b = input.peek(0, 1 << 18);
    let start = id3(b, tags).unwrap_or(0);
    if start < b.len() {
        b[start..].to_vec()
    } else {
        input.peek(start as u64, 1 << 16).to_vec()
    }
}

fn summary(codec: String, channels: String, m: Option<&Media>) -> Vec<String> {
    let mut items = vec![codec, channels];
    if let Some(m) = m.filter(|m| m.w > 0) {
        items.push(format!("{} × {}", m.w, m.h));
    }
    items.retain(|v| !v.is_empty());
    items
}

fn photo_count(media: &Media) -> usize {
    let (starts, _) = media.timeline.display_times();
    starts.len().max(media.frames.len())
}

fn picture_rows(s: &mut Section, media: &Media, kind: &str) {
    s.row("Picture size", format!("{} × {}", media.w, media.h));
    if kind == "Video" {
        s.row("Frame rate", format!("{} fps", trim(media.fps)));
    }
    if let Some(photo) = &media.photo {
        s.row("Samples", format!("{} bit RGB", photo.depth));
        if let Some((w, h)) = media.photo_source() {
            s.row("Source size", format!("{w} × {h}"));
        }
        let (index, pages) = media.photo_pages();
        if pages > 1 {
            s.row("Page", format!("{} of {pages}", index + 1));
        }
        let frames = photo_count(media);
        if frames > 1 {
            s.row("Frames", frames.to_string());
            s.row("Duration", clock(media.duration()));
        }
    } else if let Some((depth, chroma, _)) = media.native {
        s.row("Samples", format!("{depth} bit {}", samples(chroma)));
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
    fn properties(&self, s: &mut Section, body: &[u8], m: Option<&Media>) {
        s.row("Channels", self.channels.as_str());
        if self.kind == "Audio" && self.rate > 0 {
            let khz = trim(self.rate as f64 / 1000.);
            s.row("Sample rate", format!("{khz} kHz"));
        }
        if let Some(media) = m.filter(|m| m.w > 0) {
            picture_rows(s, media, self.kind);
        }
        if let Some(name) = signature(&body[..body.len().min(1 << 14)]) {
            encoder(s, &name)
        }
        if let Some(name) = self.encoder_name {
            s.row("Encoder", String::from_utf8_lossy(name));
        }
    }

    fn inspect(
        &mut self,
        body: &'a [u8],
        out: &mut Details,
        m: Option<&Media>,
    ) -> (&'static str, String) {
        if let Some(media) = m.filter(|m| m.photo.is_some()) {
            return self.picture(body, photo_count(media));
        }
        let riff = body.starts_with(b"RIFF") || body.starts_with(b"RF64");
        match body {
            h if h.starts_with(b"fLaC") => self.flac(body),
            h if h.starts_with(b"OggS") => self.ogg(body),
            _ if riff => self.riff(body),
            h if h.starts_with(b"FORM") => ("AIFF", "PCM".into()),
            [0x30, 0x26, 0xb2, 0x75, ..] => self.asf(body, out, m),
            h if h.starts_with(b"YUV4MPEG2") => {
                self.kind = "Video";
                ("YUV4MPEG2", "Uncompressed".into())
            }
            _ => self.elementary(body),
        }
    }

    fn elementary(&mut self, b: &'a [u8]) -> (&'static str, String) {
        use crate::{mp2, mp3};
        if aac::header(b).is_some() {
            ("ADTS", self.frame(Codec::Aac, b))
        } else if ac3::header(b).is_some() {
            ("Sound stream", self.frame(Codec::Dolby, b))
        } else if mp3::header(b).is_some() || mp2::header(b).is_some() {
            ("MPEG audio", self.frame(Codec::Mpa, b))
        } else {
            self.picture(b, 0)
        }
    }

    fn riff(&mut self, body: &'a [u8]) -> (&'static str, String) {
        // The RIFF form identifies WebP even if playback could not start.
        if body.get(8..12) == Some(b"WEBP") {
            return self.picture(body, 0);
        }
        let (name, more, rate) = wave(body).unwrap_or_default();
        self.tags.extend(more);
        self.rate = self.rate.max(rate);
        ("WAVE", name)
    }

    fn picture(&mut self, b: &'a [u8], n: usize) -> (&'static str, String) {
        let (name, codec) = match b {
            h if h.starts_with(b"\x89PNG") => {
                if let Some(i) = b.windows(9).position(|w| w == b"Software\0") {
                    let end = |&c: &u8| c == 0 || c > 126;
                    self.encoder_name = b[i + 9..].split(end).next()
                }
                let name = crate::photos::name(b, n).unwrap_or("PNG");
                (name, name)
            }
            [0xff, 0xd8, 0xff, ..] => ("JPEG", "JPEG"),
            h if h.starts_with(b"GIF8") => ("GIF", "GIF"),
            h if h.starts_with(b"BM") => ("BMP", "Uncompressed or run length"),
            _ if n > 0 || b.starts_with(b"RIFF") => {
                let Some(name) = crate::photos::name(b, n) else {
                    return ("Unknown", String::new());
                };
                (name, name)
            }
            _ => return ("Unknown", String::new()),
        };
        self.kind = "Picture";
        (name, codec.into())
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

#[cfg(test)]
#[path = "../../tests/photos/mod.rs"]
mod photos;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn describe(name: &str) -> Details {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, photos::fixture(name)).unwrap();
        let mut media = Media::playback(&path).unwrap();
        crate::details(&path, Some(&mut media))
    }

    #[test]
    fn webp_is_a_picture_and_wave_is_audio() {
        let webp = describe("still.webp");
        assert_eq!(webp.get("File", "Container"), Some("WebP"));
        assert_eq!(webp.get("Picture", "Codec"), Some("WebP"));
        assert_eq!(webp.get("Picture", "Samples"), Some("8 bit RGB"));
        assert_eq!(webp.get("Audio", "Codec"), None);
        assert_eq!(webp.get("File", "Duration"), None);
        assert_eq!(webp.summary, ["WebP", "4 × 2"]);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.wav");
        let bytes = b"RIFF&\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\
                     \x80\x3e\0\0\x02\0\x10\0data\x02\0\0\0\0\0";
        fs::write(&path, bytes).unwrap();
        let wave = crate::details(&path, None);
        assert_eq!(wave.get("File", "Container"), Some("WAVE"));
        assert_eq!(wave.get("Picture", "Codec"), None);
    }

    #[test]
    fn picture_details_report_animation_and_source_precision() {
        let cases = [("motion.webp", "WebP"), ("motion.apng", "APNG")];
        for (name, codec) in cases {
            let info = describe(name);
            assert_eq!(info.get("Picture", "Codec"), Some(codec));
            assert_eq!(info.get("Picture", "Duration"), Some("0:00.43"));
            assert_eq!(info.get("Picture", "Frames"), Some("2"));
        }
        let deep = describe("deep.tiff");
        assert_eq!(deep.get("Picture", "Samples"), Some("16 bit RGB"));
        assert_eq!(deep.get("Picture", "Frames"), None);
        assert_eq!(deep.get("Picture", "Duration"), None);
    }
}
