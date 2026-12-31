// Parse subtitle cues, styles and local or remote playlist entries.
use std::path::{Path, PathBuf};
/// Subtitle start time, end time in seconds and cue text.
pub type Cue = (f64, f64, String);
fn time(s: &str) -> Option<f64> {
    let s = s.replace(',', ".");
    let mut fields = s.trim().rsplit(':');
    let sec = fields.next()?.parse::<f64>().ok()?;
    let min = fields.next()?.parse::<u32>().ok()?;
    let hour = fields.next().unwrap_or("0").parse::<u32>().ok()?;
    if fields.next().is_some() || min >= 60 || !(0.0..60.0).contains(&sec) {
        return None;
    }
    Some(hour as f64 * 3600. + min as f64 * 60. + sec)
}
/// Extract timed text and ASS dialogue cues, sorted by start time. Skip entries
/// with unreadable timestamps.
pub fn subtitles(s: &str) -> Vec<Cue> {
    let s = s.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let styles = styles(&s);
    let mut cues = vec![];
    for block in s.split("\n\n") {
        let mut lines = block.lines();
        if let Some((start, end)) = lines.find_map(|line| line.split_once("-->"))
            && let (Some(a), Some(b)) = (time(start), end.split_whitespace().next().and_then(time))
            && a < b
        {
            cues.push((a, b, lines.collect::<Vec<_>>().join("\n")))
        }
    }
    for line in s.lines() {
        if let Some(dialog) = line.strip_prefix("Dialogue:") {
            let parts: Vec<_> = dialog.splitn(10, ',').collect();
            if parts.len() == 10
                && let (Some(a), Some(b)) = (time(parts[1]), time(parts[2]))
            {
                let style = styles
                    .get(parts[3].trim())
                    .map(String::as_str)
                    .unwrap_or("");
                cues.push((a, b, format!("{style}{}", parts[9].replace("\\N", "\n"))))
            }
        }
    }
    cues.sort_by(|x, y| x.0.total_cmp(&y.0));
    cues
}
/// Return the final extension in ASCII lowercase without the dot, or an empty
/// string when absent.
pub fn extension(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
/// Parse a playlist with network entries disabled and relative paths resolved
/// from the playlist's parent directory.
pub fn playlist(path: &Path, s: &str) -> Vec<PathBuf> {
    parse_playlist(path, s, false)
}
fn entry(line: &str, i: usize, pls: bool) -> Option<(usize, &str)> {
    if !pls {
        return Some((i, line));
    }
    let (key, value) = line.split_once('=')?;
    let n = key
        .to_ascii_lowercase()
        .strip_prefix("file")?
        .parse::<usize>()
        .ok()?;
    Some((n, value.trim()))
}
/// Read M3U-style lines or numbered PLS entries from text. Allow recognised
/// stream URLs only when `network` is true. Relative local entries use the
/// parent of `path`. No media files are opened.
pub fn parse_playlist(path: &Path, s: &str, network: bool) -> Vec<PathBuf> {
    let mut paths = vec![];
    let pls = extension(path) == "pls";
    for (i, line) in s
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .enumerate()
    {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((index, name)) = entry(line, i, pls) else {
            continue;
        };
        if network && crate::network::remote(Path::new(name)) {
            paths.push((index, PathBuf::from(name)))
        } else if !name.contains("://") && !name.is_empty() {
            paths.push((index, path.parent().unwrap_or(Path::new("")).join(name)))
        }
    }
    paths.sort_by_key(|p| p.0);
    paths.into_iter().map(|(_, p)| p).collect()
}

// Keep the public cue type compatible. Convert the selected ASS style to
// leading override tags so explicit dialogue overrides take precedence.
pub(crate) fn styles(text: &str) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let mut section = false;
    let mut fields = vec![];
    for row in text.lines() {
        let row = row.trim();
        if row.starts_with('[') {
            section = matches!(row, "[V4+ Styles]" | "[V4 Styles]");
            continue;
        }
        if !section {
            continue;
        }
        if let Some(names) = row.strip_prefix("Format:") {
            fields = names.split(',').map(str::trim).collect();
        }
        if let Some(style) = row.strip_prefix("Style:")
            && out.len() < 1024
            && let Some((name, tags)) = style_tags(&fields, style)
        {
            out.insert(name, tags);
        }
    }
    out
}
fn style_tags(fields: &[&str], style: &str) -> Option<(String, String)> {
    let values: Vec<_> = style.split(',').map(str::trim).collect();
    let get = |key: &str| {
        fields
            .iter()
            .position(|&v| v == key)
            .and_then(|i| values.get(i))
            .copied()
            .unwrap_or("")
    };
    let name = get("Name");
    if name.is_empty() {
        return None;
    }
    let tags = overrides(get);
    (!tags.is_empty() && tags.len() <= 512).then(|| (name.to_string(), format!("{{{tags}}}")))
}
fn overrides<'a>(get: impl Fn(&str) -> &'a str) -> String {
    let mut tags = String::new();
    for (key, tag) in [
        ("Fontname", "fn"),
        ("Fontsize", "fs"),
        ("Bold", "b"),
        ("Outline", "bord"),
        ("Alignment", "an"),
    ] {
        let v = get(key);
        if !v.is_empty() {
            tags.push_str(&format!("\\{tag}{v}"))
        }
    }
    let color = get("PrimaryColour");
    if color.starts_with("&H") {
        tags.push_str(&format!("\\1c{color}"))
    } else if let Ok(n) = color.parse::<i32>() {
        tags.push_str(&format!("\\1c&H{:06X}", n & 0xffffff))
    }
    tags
}
#[test]
fn named_style() {
    let text = "[V4+ Styles]\n\
        Format: Name,Fontsize,PrimaryColour,Alignment\n\
        Style: Talk,28,&H00FFFF00,8\n\
        [Events]\n\
        Dialogue: 0,0:00:01.25,0:00:02.50,Talk,,0,0,0,,Hello";
    assert_eq!(subtitles(text)[0].2, r"{\fs28\an8\1c&H00FFFF00}Hello");
}

#[test]
fn numbered_entries_preserve_ties_and_ignore_malformed_keys() {
    let path = Path::new("media/queue.pls");
    let text =
        "File2=b.wav\nFileX=x.wav\nfILE1= a.wav \nFile2=c.wav\nFile3=https://example.org/song";
    let expected = ["a.wav", "b.wav", "c.wav"].map(|p| Path::new("media").join(p));
    assert_eq!(playlist(path, text), expected);
}
#[test]
fn styles_bound_colour_values_and_ignore_overlong_tags() {
    let long = "x".repeat(512);
    let text = format!(
        "[V4 Styles]\nFormat: Name,PrimaryColour,Fontname\nStyle: A,-1,\n\
        Style: B,,{long}\n[Events]\nStyle: C,1,"
    );
    let result = styles(&text);
    assert_eq!(result.len(), 1);
    assert_eq!(result["A"], r"{\1c&HFFFFFF}");
}
