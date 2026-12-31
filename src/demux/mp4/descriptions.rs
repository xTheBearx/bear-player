//! Read MP4 track names, edits and changes of codec configuration.
use super::*;
pub(super) fn describe(track: &[u8], movie: f64) -> Option<(Track, State)> {
    let mdia = atom(track, b"mdia")?;
    let head = atom(mdia, b"mdhd")?;
    let new = *head.first()? == 1;
    let scale = be(head, if new { 20 } else { 12 }).filter(|&s| s > 0)? as f64;
    let handler = atom(mdia, b"hdlr")?.get(8..12)?;
    let table = atom(atom(mdia, b"minf")?, b"stbl")?;
    let entries: Vec<_> = atoms(atom(table, b"stsd")?.get(8..)?).collect();
    let &(name, entry) = entries.first()?;

    let mut t = initial(handler, name, entry)?;
    changes(&mut t, handler, &entries, table)?;
    identify(&mut t, head, mdia, new);
    rotation(&mut t, track);
    let shift = initial_shift(track, scale, movie)?;
    let state = State {
        id: 0,
        scale,
        shift,
        clock: 0,
        extends: [0; 3],
    };
    Some((t, state))
}

fn initial(handler: &[u8], name: &[u8], entry: &[u8]) -> Option<Track> {
    Some(match handler {
        b"vide" => picture(name, entry)?,
        b"soun" => sound(name, entry)?,
        b"text" | b"sbtl" | b"subt" => {
            let codec = match name {
                b"tx3g" | b"text" => Codec::Text,
                _ => Codec::Other(format!("Subtitles ({})", text(name))),
            };
            Track::new(codec, text(name))
        }
        _ => Track::new(Codec::Other(format!("Data ({})", text(name))), text(name)),
    })
}
fn mapping(map: &[u8], i: usize) -> Option<(usize, usize, usize)> {
    Some((
        be(map, 8 + 12 * i)?,
        be(map, 12 + 12 * i)?,
        be(map, 16 + 12 * i)?,
    ))
}
fn changes(t: &mut Track, handler: &[u8], entries: &[(&[u8], &[u8])], table: &[u8]) -> Option<()> {
    let private = |e: &(&[u8], &[u8])| match handler {
        b"vide" => picture(e.0, e.1).map(|t| (t.codec, t.private)),
        _ => sound(e.0, e.1).map(|t| (t.codec, t.private)),
    };
    // Later descriptions: remember where each starts to apply.
    if entries.len() > 1 && matches!(handler, b"vide" | b"soun") {
        let map = atom(table, b"stsc")?;
        let chunks = atom(table, b"stco")
            .or_else(|| atom(table, b"co64"))
            .and_then(|c| be(c, 4))?;
        let mut first = 0;
        let mut last = 1;
        for i in 0..be(map, 4)? {
            let Some((a, n, id)) = mapping(map, i) else {
                break;
            };
            if id != last
                && let Some((codec, data)) = entries.get(id.wrapping_sub(1)).and_then(private)
                && codec == t.codec
            {
                t.changes.push((first, data));
                last = id
            }
            let end = be(map, 20 + 12 * i).unwrap_or(chunks + 1);
            first += end.saturating_sub(a) * n
        }
    }
    Some(())
}
fn identify(t: &mut Track, head: &[u8], mdia: &[u8], new: bool) {
    let code = word(head, if new { 32 } else { 20 }).unwrap_or(0);
    if (0x400..0x7fff).contains(&code) {
        t.language = [10, 5, 0]
            .iter()
            .map(|s| ((code >> s & 31) as u8 + 0x60) as char)
            .filter(|c| c.is_ascii_lowercase())
            .collect();
        if t.language == "und" {
            t.language.clear()
        }
    }
    let name = atom(mdia, b"hdlr")
        .and_then(|h| h.get(24..))
        .unwrap_or_default();
    // QuickTime stores a length before the name.
    let name = match name.split_first() {
        Some((&n, rest)) if n as usize == rest.len() || n < 32 => rest,
        _ => name,
    };
    t.name = text(name);
}
fn rotation(t: &mut Track, track: &[u8]) {
    if let Some(h) = atom(track, b"tkhd")
        && let Some(m) = h.get(if h.first() == Some(&1) { 52 } else { 40 }..)
        && let (Some(a), Some(b)) = (be(m, 0), be(m, 4))
    {
        t.rotation = match (a as i32 >> 16, b as i32 >> 16) {
            (0, 1) => 90,
            (-1, 0) => 180,
            (0, -1) => 270,
            _ => 0,
        }
    }
}
fn initial_shift(track: &[u8], scale: f64, movie: f64) -> Option<f64> {
    // The first edits delay the track or start it inside the media.
    let mut shift = 0.;
    if let Some(e) = atom(track, b"edts").and_then(|e| atom(e, b"elst")) {
        let new = *e.first()? == 1;
        for i in 0..be(e, 4)?.min(1 << 16) {
            let (length, at) = if new {
                (long(e, 8 + 20 * i)?, long(e, 16 + 20 * i)? as i64)
            } else {
                (be(e, 8 + 12 * i)? as u64, be(e, 12 + 12 * i)? as i32 as i64)
            };
            if at >= 0 {
                shift -= at as f64 / scale;
                break;
            }
            shift += length as f64 / movie
        }
    }

    Some(shift)
}
