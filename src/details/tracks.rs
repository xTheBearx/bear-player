//! Build the Details sections from a parsed container and its tracks.

use super::*;

/// Describe a parsed file. The media adds what decoding has shown.
pub(crate) fn layout(
    out: &mut Details,
    (input, l): (&mut Input, &Layout),
    m: Option<(&Media, f64)>,
    missing: &[(f64, f64)],
) {
    let duration = match m {
        Some((_, d)) => d,
        None => l.duration.max(l.tracks.iter().map(end).fold(0., f64::max)),
    };
    let m = m.map(|m| m.0);

    describe_file(&mut out.sections[0], (l, input.len), duration, missing);
    let mut counts = [0; 2];
    let mut parts = Vec::new();
    for t in &l.tracks {
        let stream = Stream::read(t, input, &mut counts);
        out.sections.push(stream.section(m, l.open, &mut parts));
    }
    metadata(out, l);
    parts.retain(|v| !v.is_empty());
    out.summary = parts
}

fn end(t: &Track) -> f64 {
    let p = t.packets.iter().rev().take(32);
    let p = p.filter(|p| p.time.is_finite());
    p.map(|p| p.time + p.length as f64).fold(0., f64::max)
}
fn start(t: &Track) -> f64 {
    let p = t.packets.iter().take(32).filter(|p| p.time.is_finite());
    p.map(|p| p.time).fold(f64::MAX, f64::min)
}

fn describe_file(s: &mut Section, (l, len): (&Layout, u64), duration: f64, missing: &[(f64, f64)]) {
    s.row("Container", l.format);
    if duration > 0. {
        s.row("Duration", clock(duration));
        s.row("Overall bit rate", pace(len as f64 * 8. / duration));
    }
    let lost: u64 = l.holes.ranges().iter().map(|r| r.end - r.start).sum();
    let whole = l.expected.max(len);
    if lost > 0 {
        s.row(
            "Missing data",
            format!("{:.1} % of the file", lost as f64 * 100. / whole as f64),
        );
    }
    let list: Vec<_> = missing
        .iter()
        .take(12)
        .map(|r| format!("{} – {}", clock(r.0), clock(r.1)))
        .collect();
    let more = missing.len().saturating_sub(12);
    let more = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    s.row("Missing parts", list.join(", ") + &more);
    if l.damaged && lost == 0 {
        s.row("Condition", "Damaged. Unreadable parts are passed over");
    }
}

fn origin_tag(key: &str) -> bool {
    let low = key.to_lowercase();
    let made = [
        "encod",
        "writing",
        "multiplex",
        "software",
        "tool",
        "creat",
        "brand",
        "handler",
        "maker",
        "make",
        "model",
    ];
    made.iter().any(|w| low.contains(w))
}
fn metadata(out: &mut Details, l: &Layout) {
    let mut origin = Section {
        title: "Origin".into(),
        rows: vec![],
    };
    let mut tags = Section {
        title: "Tags".into(),
        rows: vec![],
    };
    for (key, value) in &l.tags {
        let to = if origin_tag(key) {
            &mut origin
        } else {
            &mut tags
        };
        to.row(key, value.as_str());
    }
    if !l.chapters.is_empty() {
        tags.row("Chapters", l.chapters.len().to_string());
    }
    if !l.fonts.is_empty() {
        tags.row("Attached fonts", l.fonts.len().to_string());
    }
    for s in [origin, tags] {
        if !s.rows.is_empty() {
            out.sections.push(s)
        }
    }
}

struct Stream<'a> {
    track: &'a Track,
    kind: &'static str,
    main: bool,
    unknown: bool,
    heads: Vec<Vec<u8>>,
}

impl<'a> Stream<'a> {
    fn category(t: &Track) -> (&'static str, bool) {
        match &t.codec {
            c if c.video() => ("Video", false),
            c if c.audio() => ("Audio", false),
            c if c.text() => ("Subtitles", false),
            _ if t.size[0] > 0 => ("Video", true),
            _ if t.rate > 0 || t.channels > 0 => ("Audio", true),
            _ => ("Other", true),
        }
    }
    fn read(t: &'a Track, input: &mut Input, counts: &mut [usize; 2]) -> Self {
        let (kind, unknown) = Self::category(t);
        let i = match kind {
            "Video" => 0,
            "Audio" => 1,
            _ => 2,
        };
        let main = i < 2 && counts[i] == 0 && !unknown;
        if i < 2 && !unknown {
            counts[i] += 1
        }
        let mut heads: Vec<Vec<u8>> = vec![];
        for p in t.packets.iter().take(3) {
            heads.push(read(input, t, p))
        }

        Self {
            track: t,
            kind,
            main,
            unknown,
            heads,
        }
    }
    fn note(&self) -> &'static str {
        if self.unknown {
            " (cannot be played)"
        } else {
            ""
        }
    }
    fn first(&self) -> &[u8] {
        self.heads.first().map_or(&[], Vec::as_slice)
    }

    fn section(&self, m: Option<&Media>, open: bool, parts: &mut Vec<String>) -> Section {
        let t = self.track;
        let mut s = Section {
            title: self.kind.into(),
            rows: vec![],
        };
        let m = m.filter(|_| self.main);
        match self.kind {
            "Video" => self.picture(&mut s, m, parts),
            "Audio" => self.sound(&mut s, m, parts),
            _ => {
                s.row("Format", t.codec.name().to_string());
                if !t.cues.is_empty() && !open {
                    s.row("Entries", t.cues.len().to_string());
                }
            }
        }
        self.statistics(&mut s, open);
        self.encoders(&mut s);
        s.row("Code in the file", t.tag.as_str());
        s
    }

    fn picture(&self, s: &mut Section, m: Option<&Media>, parts: &mut Vec<String>) {
        let t = self.track;
        let first = self.first();
        let (name, profile) = video(t, first);

        s.row("Codec", name.clone() + self.note());
        s.row("Profile", profile);
        if t.codec == Codec::Prores
            && let Some(f) = prores::header(first)
        {
            let name = String::from_utf8_lossy(&f.vendor);
            s.row("Encoder", name.trim_matches(['\0', ' ']));
        }

        let ([w, h], fps) = self.dimensions(s, m);
        self.sample_format(s, m);
        if self.main {
            parts.push(name);
            parts.push(format!("{w} × {h}"));
            if fps > 0. {
                parts.push(format!("{} fps", trim(fps)))
            }
        }
    }

    fn dimensions(&self, s: &mut Section, m: Option<&Media>) -> ([usize; 2], f64) {
        let t = self.track;
        let [w, h] = m.map_or(t.size, |m| [m.w, m.h]);
        if w > 0 {
            s.row("Picture size", format!("{w} × {h}"));
        }
        let pixel = crate::shape::pixel(t, &self.heads, [w, h]);
        if pixel != 1. {
            let whole = (w as f64 * pixel).round();
            s.row("Shown as", format!("{whole} × {h}"));
        }
        let fps = m.map_or(t.fps, |m| m.fps);
        if fps > 0. {
            s.row("Frame rate", format!("{} fps", trim(fps)));
        }
        ([w, h], fps)
    }
    fn sample_format(&self, s: &mut Section, m: Option<&Media>) {
        let t = self.track;
        if let Some((depth, chroma, signal)) = m.and_then(|m| m.native) {
            s.row("Samples", format!("{depth} bit {}", samples(chroma)));
            if chroma != Chroma::Rgb {
                color(s, signal)
            }
        }
        if t.interlaced {
            s.row("Scan", "Interlaced");
        }
        if t.rotation != 0 {
            s.row("Rotation", format!("{}°", t.rotation));
        }
    }

    fn sound(&self, s: &mut Section, m: Option<&Media>, parts: &mut Vec<String>) {
        let t = self.track;
        let first = self.first();
        let output = m.map_or(0, |m| m.rate as usize);
        let (name, profile, rate, channels) = sound(t, first, output);
        s.row("Codec", name.clone() + self.note());
        s.row("Profile", profile);
        s.row("Channels", channels.clone());
        let rate = if rate > 0 { rate } else { output };
        if rate > 0 {
            s.row("Sample rate", format!("{} kHz", trim(rate as f64 / 1000.)));
        }
        if self.main {
            parts.push(format!("{name} {channels}"))
        }
    }

    fn statistics(&self, s: &mut Section, open: bool) {
        let t = self.track;
        if t.language != "und" {
            s.row("Language", t.language.as_str());
        }
        if !matches!(
            t.name.as_str(),
            "VideoHandler" | "SoundHandler" | "SubtitleHandler"
        ) {
            s.row("Title", t.name.as_str());
        }
        let time = end(t) - start(t);
        if matches!(self.kind, "Video" | "Audio") && time > 0.5 && t.packets.len() > 1 && !open {
            s.row("Bit rate", pace(t.bytes() as f64 * 8. / time));
        }
        if self.kind == "Video" && !t.packets.is_empty() && !open {
            self.count_pictures(s)
        }
    }
    fn count_pictures(&self, s: &mut Section) {
        let t = self.track;
        let shown = t.packets.iter().filter(|p| !p.hidden).count();
        s.row("Pictures", shown.to_string());
        let keys = t.packets.iter().filter(|p| p.key).count();
        if keys > 0 && keys < shown {
            s.row(
                "Key pictures",
                format!("{keys}, one in {}", (shown as f64 / keys as f64).round()),
            );
        }
    }

    fn encoders(&self, s: &mut Section) {
        let t = self.track;
        let mut names: Vec<String> = vec![];
        for b in std::iter::once(&t.private).chain(&self.heads) {
            if let Some(text) = signature(b).filter(|t| !names.contains(t)) {
                names.push(text)
            }
        }
        for text in &names {
            encoder(s, text)
        }
        if let Some(v) = part_2(t, &self.heads) {
            s.row("Encoder", v.encoder.name());
        }
    }
}

#[test]
fn unplayable_tracks_do_not_displace_the_main_audio_summary() {
    let mut l = Layout::new("Test");
    let mut other = Track::new(Codec::Other("Mystery".to_string()), "");
    other.channels = 6;
    let mut pcm = Track::new(Codec::Pcm, "");
    pcm.channels = 2;
    pcm.rate = 48000;
    l.tracks.extend([other, pcm, Track::new(Codec::Pcm, "")]);
    let mut out = Details::default();
    out.section("File");
    let mut input = Input::new(Box::new(std::io::Cursor::new(vec![0u8]))).unwrap();
    layout(&mut out, (&mut input, &l), None, &[]);
    assert_eq!(
        out.get("Audio", "Codec"),
        Some("Mystery (cannot be played)")
    );
    assert_eq!(out.summary, [format!("{} Stereo", Codec::Pcm.name())]);
    assert_eq!(out.get("Audio", "Sample rate"), Some("48 kHz"));
}
