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
        if let Some((start, end)) = lines.find_map(|line| line.split_once("-->")) {
            if let (Some(a), Some(b)) = (time(start), end.split_whitespace().next().and_then(time))
            {
                if a < b {
                    cues.push((a, b, lines.collect::<Vec<_>>().join("\n")))
                }
            }
        }
    }
    for line in s.lines() {
        if let Some(dialog) = line.strip_prefix("Dialogue:") {
            let parts: Vec<_> = dialog.splitn(10, ',').collect();
            if parts.len() == 10 {
                if let (Some(a), Some(b)) = (time(parts[1]), time(parts[2])) {
                    let style = styles
                        .get(parts[3].trim())
                        .map(String::as_str)
                        .unwrap_or("");
                    cues.push((a, b, format!("{style}{}", parts[9].replace("\\N", "\n"))))
                }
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
        let (index, name) = if pls {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let Some(n) = key
                .to_ascii_lowercase()
                .strip_prefix("file")
                .and_then(|x| x.parse::<usize>().ok())
            else {
                continue;
            };
            (n, value.trim())
        } else {
            (i, line)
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
        if let Some(style) = row.strip_prefix("Style:") {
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
            if name.is_empty() || out.len() >= 1024 {
                continue;
            }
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
            if !tags.is_empty() && tags.len() <= 512 {
                out.insert(name.to_string(), format!("{{{tags}}}"));
            }
        }
    }
    out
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
