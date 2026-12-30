//! Build the Details sections from a parsed container and its tracks.

use super::*;

/// Describe a parsed file. The media adds what decoding has shown.
pub(crate) fn layout(
    out: &mut Details,
    input: &mut Input,
    l: &Layout,
    m: Option<(&Media, f64)>,
    missing: &[(f64, f64)],
) {
    let end = |t: &Track| {
        let p = t.packets.iter().rev().take(32);
        let p = p.filter(|p| p.time.is_finite());
        p.map(|p| p.time + p.length as f64).fold(0., f64::max)
    };
    let start = |t: &Track| {
        let p = t.packets.iter().take(32).filter(|p| p.time.is_finite());
        p.map(|p| p.time).fold(f64::MAX, f64::min)
    };
    let duration = match m {
        Some((_, d)) => d,
        None => l.duration.max(l.tracks.iter().map(end).fold(0., f64::max)),
    };
    let m = m.map(|m| m.0);
    let s = out.sections.first_mut().unwrap();
    s.row("Container", l.format);
    if duration > 0. {
        s.row("Duration", clock(duration));
        s.row("Overall bit rate", pace(input.len as f64 * 8. / duration));
    }
    let lost: u64 = l.holes.ranges().iter().map(|r| r.end - r.start).sum();
    let whole = l.expected.max(input.len);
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
    let mut origin = Section {
        title: "Origin".into(),
        rows: vec![],
    };
    let mut tags = Section {
        title: "Tags".into(),
        rows: vec![],
    };
    for (key, value) in &l.tags {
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
        let to = if made.iter().any(|w| low.contains(w)) {
            &mut origin
        } else {
            &mut tags
        };
        to.row(key, value.as_str());
    }
    let mut counts = [0; 2];
    let mut parts = vec![];
    for t in &l.tracks {
        let (kind, unknown) = match &t.codec {
            c if c.video() => ("Video", false),
            c if c.audio() => ("Audio", false),
            c if c.text() => ("Subtitles", false),
            _ if t.size[0] > 0 => ("Video", true),
            _ if t.rate > 0 || t.channels > 0 => ("Audio", true),
            _ => ("Other", true),
        };
        let i = match kind {
            "Video" => 0,
            "Audio" => 1,
            _ => 2,
        };
        let main = i < 2 && counts[i] == 0 && !unknown;
        if i < 2 && !unknown {
            counts[i] += 1
        }
        let mut s = Section {
            title: kind.into(),
            rows: vec![],
        };
        let mut heads: Vec<Vec<u8>> = vec![];
        for p in t.packets.iter().take(3) {
            heads.push(read(input, t, p))
        }
        let first = heads.first().map_or(&[][..], |v| v);
        let note = if unknown { " (cannot be played)" } else { "" };
        match kind {
            "Video" => {
                let (name, profile) = video(t, first);
                let m = m.filter(|_| main);
                s.row("Codec", name.clone() + note);
                s.row("Profile", profile);
                if t.codec == Codec::Prores
                    && let Some(f) = prores::header(first)
                {
                    let name = String::from_utf8_lossy(&f.vendor);
                    s.row("Encoder", name.trim_matches(['\0', ' ']));
                }
                let [w, h] = m.map_or(t.size, |m| [m.w, m.h]);
                if w > 0 {
                    s.row("Picture size", format!("{w} × {h}"));
                }
                let pixel = crate::shape::pixel(t, &heads, [w, h]);
                if pixel != 1. {
                    let whole = (w as f64 * pixel).round();
                    s.row("Shown as", format!("{whole} × {h}"));
                }
                let fps = m.map_or(t.fps, |m| m.fps);
                if fps > 0. {
                    s.row("Frame rate", format!("{} fps", trim(fps)));
                }
                if let Some((depth, chroma, signal)) = m.and_then(|m| m.native) {
                    s.row("Samples", format!("{depth} bit {}", samples(chroma)));
                    if chroma != Chroma::Rgb {
                        color(&mut s, signal)
                    }
                }
                if t.interlaced {
                    s.row("Scan", "Interlaced");
                }
                if t.rotation != 0 {
                    s.row("Rotation", format!("{}°", t.rotation));
                }
                if main {
                    parts.push(name);
                    parts.push(format!("{w} × {h}"));
                    if fps > 0. {
                        parts.push(format!("{} fps", trim(fps)))
                    }
                }
            }
            "Audio" => {
                let output = m.filter(|_| main).map_or(0, |m| m.rate as usize);
                let (name, profile, rate, channels) = sound(t, first, output);
                s.row("Codec", name.clone() + note);
                s.row("Profile", profile);
                s.row("Channels", channels.clone());
                let rate = if rate > 0 { rate } else { output };
                if rate > 0 {
                    s.row("Sample rate", format!("{} kHz", trim(rate as f64 / 1000.)));
                }
                if main {
                    parts.push(format!("{name} {channels}"))
                }
            }
            _ => {
                s.row(
                    "Format",
                    t.codec.name().to_string() + if i == 2 && unknown { "" } else { note },
                );
                if !t.cues.is_empty() && !l.open {
                    s.row("Entries", t.cues.len().to_string());
                }
            }
        }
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
        if i < 2 && time > 0.5 && t.packets.len() > 1 && !l.open {
            s.row("Bit rate", pace(t.bytes() as f64 * 8. / time));
        }
        if i == 0 && !t.packets.is_empty() && !l.open {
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
        let mut names: Vec<String> = vec![];
        for b in std::iter::once(&t.private).chain(&heads) {
            if let Some(text) = signature(b).filter(|t| !names.contains(t)) {
                names.push(text)
            }
        }
        for text in &names {
            encoder(&mut s, text)
        }
        if let Some(v) = part_2(t, &heads) {
            s.row("Encoder", v.encoder.name());
        }
        s.row("Code in the file", t.tag.as_str());
        out.sections.push(s)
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
    parts.retain(|v| !v.is_empty());
    out.summary = parts
}
