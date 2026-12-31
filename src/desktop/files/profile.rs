//! Validate a whole profile document before publishing any of its records.

use super::*;
use std::io::{self, ErrorKind, Read};

fn invalid(detail: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, detail)
}

// A dangling symlink is a damaged profile, not permission to replace it.
pub(in crate::desktop) fn optional(path: &Path, limit: u64) -> io::Result<Option<String>> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => match path.symlink_metadata() {
            Err(m) if m.kind() == ErrorKind::NotFound => return Ok(None),
            _ => return Err(e),
        },
        Err(e) => return Err(e),
    };
    if !file.metadata()?.is_file() {
        return Err(invalid("Expected a regular file"));
    }
    let mut text = String::new();
    if file.take(limit + 1).read_to_string(&mut text)? as u64 > limit {
        return Err(invalid("File exceeds the profile size limit"));
    }
    Ok(Some(text))
}

fn entry(line: &str) -> Option<(PathBuf, f64)> {
    let (seconds, path) = line.split_once('\t')?;
    let t: f64 = seconds.parse().ok()?;
    if !t.is_finite() || t < 0. || path.is_empty() || path.contains(['\0', '\r']) {
        return None;
    }
    Some((path.into(), t))
}

fn history_entries(text: &str) -> io::Result<std::str::Lines<'_>> {
    let mut lines = text.lines();
    if lines
        .clone()
        .next()
        .is_some_and(|s| s.parse::<u8>().is_ok())
    {
        lines.next();
        if !lines
            .clone()
            .next_back()
            .is_some_and(|s| s.starts_with("skin="))
        {
            return Err(invalid("Incomplete legacy history"));
        }
        lines.next_back();
    }
    Ok(lines)
}
impl History {
    pub(super) fn list(&mut self) -> io::Result<()> {
        let Some(path) = &self.file else {
            return Ok(());
        };
        let Some(text) = optional(path, 2 << 20)? else {
            return Ok(());
        };
        let mut rows = self.recent.clone();
        for line in history_entries(&text)? {
            let row = entry(line).ok_or_else(|| invalid("Invalid history"))?;
            if rows.len() < 20 && !rows.iter().any(|r| r.0 == row.0) {
                rows.push(row);
            }
        }
        self.recent = rows;
        Ok(())
    }
}

fn boolean(value: &str) -> io::Result<bool> {
    match value {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(invalid("Expected on or off")),
    }
}

fn number<T: std::str::FromStr>(value: &str, supported: impl Fn(&T) -> bool) -> io::Result<T> {
    value
        .parse()
        .ok()
        .filter(supported)
        .ok_or_else(|| invalid("Unsupported settings value"))
}

impl History {
    fn assign(&mut self, key: &str, value: &str) -> io::Result<()> {
        match key {
            "look" => {
                self.look = Look::ALL
                    .into_iter()
                    .find(|l| l.name() == value)
                    .ok_or_else(|| invalid("Unknown theme"))?;
            }
            "accent" => {
                self.accent = Some(number(value, |i| *i < COLORS.len())?);
            }
            "size" => {
                self.size = Some(number(value, |v| zoom::SIZES.contains(v))?);
            }
            "channels" => {
                self.channels = number(value, |v| matches!(v, 1 | 2 | 6 | 8))?;
            }
            "recent" => self.keep = boolean(value)?,
            "skip" => self.skip = boolean(value)?,
            "card" => self.card = boolean(value)?,
            // Legacy decoder consent is never imported.
            "decode" => {
                boolean(value)?;
            }
            _ => return Err(invalid("Unknown setting")),
        }
        Ok(())
    }

    pub(super) fn restore(&mut self, text: &str) -> io::Result<()> {
        let mut parsed = Self::default();
        let mut seen = std::collections::HashSet::new();
        for line in text.lines() {
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| invalid("Incomplete setting"))?;
            if !seen.insert(key.trim()) {
                return Err(invalid("Duplicate setting"));
            }
            parsed.assign(key.trim(), value.trim())?;
        }
        if seen.is_empty() {
            return Err(invalid("Empty settings file"));
        }
        parsed.file = self.file.take();
        *self = parsed;
        Ok(())
    }

    pub(super) fn load(&mut self) -> io::Result<bool> {
        let Some(path) = self.settings() else {
            return Ok(false);
        };
        if let Some(data) = optional(&path, 64 << 10)? {
            self.restore(&data)?;
            return Ok(false);
        }
        self.file.as_deref().map_or(Ok(false), Path::try_exists)
    }
}
