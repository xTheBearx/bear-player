//! Decode user data, iTunes priming and single-range edit lists.
use super::*;
/// Encoder names, titles and other text in the user data of a movie.
pub(super) fn details(layout: &mut Layout, b: &[u8]) {
    for (_, data) in atoms(b).filter(|(k, _)| *k == b"udta") {
        for (key, value) in atoms(data) {
            // Classic QuickTime text: length, language and characters.
            if key[0] == 0xa9
                && let Some(n) = word(value, 0)
                && let Some(v) = value.get(4..4 + n)
            {
                layout.tag(label(key), text(v))
            }
        }
        if let Some(meta) = atom(data, b"meta") {
            let meta = if atom(meta, b"hdlr").is_some() {
                meta
            } else {
                meta.get(4..).unwrap_or_default()
            };
            items(layout, meta)
        }
    }
    if let Some(meta) = atom(b, b"meta") {
        items(layout, meta)
    }
}

fn label(key: &[u8]) -> &'static str {
    match key {
        b"\xa9nam" => "Title",
        b"\xa9ART" => "Artist",
        b"\xa9alb" => "Album",
        b"\xa9day" => "Date",
        b"\xa9too" | b"\xa9enc" => "Encoder",
        b"\xa9swr" => "Software",
        b"\xa9cmt" => "Comment",
        b"\xa9gen" => "Genre",
        b"\xa9wrt" => "Composer",

        _ => description_label(key),
    }
}
fn description_label(key: &[u8]) -> &'static str {
    match key {
        b"\xa9mak" => "Device maker",
        b"\xa9mod" => "Device model",
        b"desc" | b"\xa9des" => "Description",
        b"cprt" | b"\xa9cpy" => "Copyright",
        b"\xa9xyz" => "Location",
        _ => "",
    }
}
fn items(layout: &mut Layout, meta: &[u8]) {
    let keys: Vec<String> = atom(meta, b"keys")
        .and_then(|k| k.get(8..))
        .map(|k| atoms(k).map(|(_, v)| text(v)).collect())
        .unwrap_or_default();
    for (key, value) in atoms(atom(meta, b"ilst").unwrap_or_default()) {
        let Some(data) = atom(value, b"data").filter(|d| be(d, 0) == Some(1)) else {
            continue;
        };
        let value = text(&data[8.min(data.len())..]);
        let named = keys.get(number(key).wrapping_sub(1) as usize);
        let name = match named.and_then(|k| k.rsplit('.').next()) {
            Some("software") => "Software",
            Some("make") => "Device maker",
            Some("model") => "Device model",
            Some("creationdate") => "Date",
            Some("title") => "Title",
            _ => label(key),
        };
        if !name.is_empty() {
            layout.tag(name, value)
        }
    }
}
/// Apple's gapless metadata: encoder delay and padding in samples.
pub(super) fn priming(b: &[u8]) -> Option<(usize, usize)> {
    let meta = atom(atom(b, b"udta")?, b"meta")?;
    for (_, tag) in atoms(atom(meta.get(4..)?, b"ilst")?).filter(|(k, _)| *k == b"----") {
        if atom(tag, b"name")?.get(4..)? == b"iTunSMPB" {
            let data = std::str::from_utf8(atom(tag, b"data")?.get(8..)?).ok()?;
            let mut words = data.split_whitespace().skip(1);
            let mut next = || usize::from_str_radix(words.next()?, 16).ok();
            let pair = (next()?, next()?);
            return (pair.0 <= 16384 && pair.1 <= 16384).then_some(pair);
        }
    }
    None
}
/// Apply the ends of an edit list. Only a single range is honoured.
pub(super) fn limits(t: &mut Track, s: &State, e: &[u8], movie: f64) {
    let (real, start) = edits(e, movie);
    let Some(&(length, at)) = real.first() else {
        return;
    };
    if t.codec.audio() {
        t.skip = at as f64 / s.scale
    }
    if real.len() == 1 && length > 0 {
        t.end = start + length as f64 / movie;
        // Rounding of the movie clock must not drop a picture.
        if t.codec.video() {
            t.end += 1.5 / movie
        }
    }
    if t.codec.video() {
        for p in &mut t.packets {
            p.hidden = p.time < start - 0.001 || p.time >= t.end
        }
        if t.packets.iter().all(|p| p.hidden) {
            for p in &mut t.packets {
                p.hidden = false
            }
        }
    }
}

fn edits(e: &[u8], movie: f64) -> (Vec<(u64, i64)>, f64) {
    let new = e.first() == Some(&1);
    let width = if new { 20 } else { 12 };
    let entry = |i: usize| {
        Some(if new {
            (long(e, 8 + width * i)?, long(e, 16 + width * i)? as i64)
        } else {
            (
                be(e, 8 + width * i)? as u64,
                be(e, 12 + width * i)? as i32 as i64,
            )
        })
    };
    let real: Vec<_> = (0..be(e, 4).unwrap_or(0).min(1 << 16))
        .filter_map(entry)
        .filter(|v| v.1 >= 0)
        .collect();
    let start = (0..be(e, 4).unwrap_or(0).min(1 << 16))
        .filter_map(entry)
        .take_while(|v| v.1 < 0)
        .map(|v| v.0 as f64 / movie)
        .sum::<f64>();

    (real, start)
}
