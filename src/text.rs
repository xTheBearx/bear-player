use std::path::{Path, PathBuf};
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
pub fn subtitles(s: &str) -> Vec<Cue> {
    let s = s.trim_start_matches('\u{feff}').replace("\r\n", "\n");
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
                    cues.push((a, b, parts[9].replace("\\N", "\n")))
                }
            }
        }
    }
    cues.sort_by(|x, y| x.0.total_cmp(&y.0));
    cues
}
pub fn extension(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
pub fn playlist(path: &Path, s: &str) -> Vec<PathBuf> {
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
        if !name.contains("://") && !name.is_empty() {
            paths.push((index, path.parent().unwrap_or(Path::new("")).join(name)))
        }
    }
    paths.sort_by_key(|p| p.0);
    paths.into_iter().map(|(_, p)| p).collect()
}
