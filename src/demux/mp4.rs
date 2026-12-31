// ISO 14496-12 base media and QuickTime files, whole or fragmented. Sample
// tables are read as far as they are consistent.
use super::*;
use crate::{
    be, chapters,
    containers::{atom, atoms},
    mix, wave_format,
};
fn word(b: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize)
}
fn long(b: &[u8], p: usize) -> Option<u64> {
    Some(number(b.get(p..p + 8)?))
}
fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim_matches('\0').to_string()
}
fn known(kind: &[u8]) -> bool {
    matches!(
        kind,
        b"ftyp"
            | b"moov"
            | b"mdat"
            | b"free"
            | b"skip"
            | b"wide"
            | b"moof"
            | b"sidx"
            | b"styp"
            | b"pnot"
            | b"uuid"
            | b"mfra"
            | b"meta"
            | b"emsg"
            | b"prft"
            | b"ssix"
            | b"pdin"
            | b"junk"
            | b"udta"
            | b"PICT"
            | b"bloc"
    )
}
pub fn matches(head: &[u8]) -> bool {
    head.len() >= 8 && known(&head[4..8]) && (be(head, 0) >= Some(8) || be(head, 0) < Some(2))
}
struct Element {
    kind: [u8; 4],
    start: u64,
    body: u64,
    end: u64,
}
/// Boxes at the top level. After damage the walk goes on at the next box
/// whose name and size make sense.
fn walk(input: &mut Input, layout: &mut Layout) -> Option<Vec<Element>> {
    let mut list = vec![];
    let mut pos = 0;
    while pos + 8 <= input.len {
        index::active()?;
        let len = input.len;
        let h = input.peek(pos, 16);
        let mut size = be(h, 0)? as u64;
        let kind: [u8; 4] = h[4..8].try_into().unwrap();
        let mut head = 8;
        if size == 1 && h.len() == 16 {
            size = number(&h[8..16]);
            head = 16
        }
        if size == 0 && known(&kind) {
            size = len - pos
        }
        if size < head
            || !kind.iter().all(|c| c.is_ascii_graphic() || *c == b' ')
            || !known(&kind) && pos.checked_add(size).is_none_or(|e| e > len)
        {
            // Trailing garbage after a complete movie is not a fault.
            if list.iter().any(|b: &Element| &b.kind == b"moov") && len - pos < 1 << 16 {
                break;
            }
            layout.damaged = true;
            let next = input.find(pos + 1, len, 16, |b| {
                b.len() >= 16
                    && matches!(&b[4..8], b"moov" | b"moof" | b"mdat" | b"styp" | b"sidx")
                    && be(b, 0).is_some_and(|n| n == 1 || (24..1 << 31).contains(&n))
                    && (matches!(&b[4..8], b"mdat")
                        || matches!(&b[12..16], b"mvhd" | b"mfhd" | b"cmov")
                        || b[4] == b's')
            });
            match next {
                Some(p) => pos = p,
                None => break,
            }
            continue;
        }
        let end = pos.checked_add(size)?;
        list.push(Element {
            kind,
            start: pos,
            body: pos + head,
            end: end.min(len),
        });
        if end > len {
            layout.truncated(len, end);
            break;
        }
        if list.len() > 2_000_000 {
            break;
        }
        pos = end
    }
    Some(list)
}
/// Why a file without a usable index cannot play.
pub fn reason(input: &mut Input) -> String {
    let mut scratch = Layout::new("");
    let boxes = walk(input, &mut scratch).unwrap_or_default();
    if boxes.iter().any(|b| &b.kind == b"moov") {
        return "The file's index is damaged or describes no playable track".into();
    }
    if boxes.iter().any(|b| &b.kind == b"mdat") {
        return "This MP4 has its index (moov) at the end, which is missing. \
                Download the rest, or use File › Repair"
            .into();
    }
    if input.peek(0, 4096).iter().all(|&b| b == 0) {
        return super::START.into();
    }
    "Unsupported or invalid file".into()
}
/// The index of a movie and its tracks, each with the box that describes it.
pub fn model(input: &mut Input) -> Option<(Vec<u8>, Vec<(Track, Vec<u8>)>)> {
    let layout = parse(input, Holes::default())?;
    let boxes = walk(input, &mut Layout::new(""))?;
    let index = boxes.iter().find(|b| &b.kind == b"moov")?;
    let data = input.get(index.body, (index.end - index.body) as usize)?;
    let data = data.to_vec();
    // The same tracks as in the layout, which leaves odd ones out.
    let models: Vec<_> = atoms(&data)
        .filter(|(k, b)| *k == b"trak" && describe(b, 1.).is_some())
        .map(|t| t.1.to_vec())
        .collect();
    (models.len() == layout.tracks.len()).then_some(())?;
    Some((data, layout.tracks.into_iter().zip(models).collect()))
}
/// Where the media data of a file without an index lies.
pub fn media(input: &mut Input) -> (u64, u64) {
    let found = input.find(0, 1 << 20, 16, |b| b.get(4..8) == Some(b"mdat"));
    let Some(pos) = found else {
        return (0, input.len);
    };
    let head = input.peek(pos, 16).to_vec();
    let size = be(&head, 0).unwrap_or(0) as u64;
    let (body, size) = match head.get(8..16) {
        Some(b) if size == 1 => (pos + 16, number(b)),
        _ => (pos + 8, size),
    };
    // The size is filled in last, if at all.
    let end = pos.saturating_add(size);
    if end > body && end <= input.len {
        (body, end)
    } else {
        (body, input.len)
    }
}
struct State {
    id: usize,
    scale: f64,
    /// Seconds added to media times, from the edit list.
    shift: f64,
    clock: u64,
    /// Defaults of fragments: duration, size and flags.
    extends: [usize; 3],
}
pub fn parse(input: &mut Input, mut holes: Holes) -> Option<Layout> {
    let mut layout = Layout::new("MP4");
    let boxes = walk(input, &mut layout)?;
    for r in layout.holes.ranges() {
        holes.add(r.clone())
    }
    layout.holes = holes;
    let mut states = vec![];
    if let Some(head) = boxes.iter().find(|b| &b.kind == b"ftyp") {
        let b = input.get(head.body, 4)?;
        if b == b"qt  " {
            layout.format = "QuickTime"
        }
        let brand = text(b);
        layout.tag("Brand", brand)
    } else {
        layout.format = "QuickTime"
    }
    let fragmented = boxes.iter().any(|b| &b.kind == b"moof");
    let mut found = false;
    for b in &boxes {
        match &b.kind {
            b"moov" => {
                // A damaged index may be followed by a good one.
                let data = input.get(b.body, (b.end - b.body) as usize)?.to_vec();
                let data = match atom(&data, b"cmov") {
                    Some(c) => {
                        let c = atom(c, b"cmvd")?;
                        let size = be(c, 0).filter(|&n| n < 256 << 20)?;
                        crate::inflate::unpack(&c[4..], size)?.get(8..)?.to_vec()
                    }
                    None => data,
                };
                if !found {
                    found = movie(&mut layout, &data, &mut states, fragmented).is_some();
                    captions(input, &mut layout)
                }
            }
            b"moof" if found => {
                let data = input.get(b.body, (b.end - b.body) as usize)?.to_vec();
                if fragment(&mut layout, &mut states, &data, b.start, input.len).is_none() {
                    layout.damaged = true
                }
            }
            _ => (),
        }
    }
    if !found {
        layout = salvage(input, &boxes, layout)?
    }
    for (t, s) in layout.tracks.iter_mut().zip(&states) {
        if fragmented && s.shift < 0. && t.codec.audio() {
            t.skip = -s.shift
        }
    }
    // Parameter sets of the stream itself come before those of the class.
    for t in &mut layout.tracks {
        if t.codec == Codec::Avc
            && t.private.starts_with(&[0, 0, 1])
            && let Some(p) = t.packets.first()
            && mxf::equipped(input.peek(p.pos, (p.size as usize).min(1 << 12)))
        {
            t.private.clear()
        }
    }
    layout.settle();
    layout.damaged |= layout.holes.any();
    // Packets may lie in parts which have not arrived.
    let end = layout
        .tracks
        .iter()
        .flat_map(|t| t.packets.last())
        .map(|p| p.pos + p.size as u64)
        .max()
        .unwrap_or(0);
    layout.truncated(input.len, end);
    // Later fragments are missing without a trace of their length.
    if fragmented
        && let Some(r) = layout.holes.ranges().last().filter(|r| r.end >= input.len)
        && r.start > 0
    {
        let last = layout.tracks.iter().flat_map(|t| t.packets.last());
        let time = last.map(|p| p.time + p.length as f64).fold(0., f64::max);
        layout.duration = layout
            .duration
            .max(time * input.len as f64 / r.start as f64)
    }
    layout.origin = layout.damaged.then_some(0.);
    layout
        .tracks
        .iter()
        .any(|t| !t.packets.is_empty())
        .then_some(layout)
}
/// Shape of the pixels from the matrices of a track and of the movie, which
/// may scale the two directions differently.
fn stretch(track: &[u8], movie: &[u8]) -> Option<f64> {
    let matrix = |h: &[u8], at: usize| -> Option<[f64; 4]> {
        let m = h.get(if h.first()? == &1 { at + 12 } else { at }..)?;
        let v = |at| be(m, at).map(|v| v as i32 as f64 / 65536.);
        Some([v(0)?, v(4)?, v(12)?, v(16)?])
    };
    let [a, b, c, d] = matrix(track, 40)?;
    let [e, f, g, h] = matrix(movie, 36).unwrap_or([1., 0., 0., 1.]);
    let across = (a * e + b * g).hypot(a * f + b * h);
    let down = (c * e + d * g).hypot(c * f + d * h);
    let v = across / down;
    (v.is_finite() && (v - 1.).abs() > 0.01).then_some(v)
}
fn movie(layout: &mut Layout, b: &[u8], states: &mut Vec<State>, fragmented: bool) -> Option<()> {
    layout.chapters = chapters::mp4(b).unwrap_or_default();
    let header = atom(b, b"mvhd").unwrap_or_default();
    let clock = |h: &[u8]| {
        let new = h.first() == Some(&1);
        let scale = be(h, if new { 20 } else { 12 }).filter(|&s| s > 0)?;
        let n = if new { long(h, 24)? } else { be(h, 16)? as u64 };
        Some((scale as f64, n as f64 / scale as f64))
    };
    let (scale, duration) = clock(header).unwrap_or((1000., 0.));
    if duration < 1e7 {
        layout.duration = duration
    }
    details(layout, b);
    let mut refs = vec![];
    for (_, track) in atoms(b).filter(|(k, _)| *k == b"trak") {
        let id = atom(track, b"tkhd")
            .and_then(|h| be(h, if h.first() == Some(&1) { 20 } else { 12 }))
            .unwrap_or(0);
        for (_, r) in atoms(track).filter(|(k, _)| *k == b"tref") {
            if let Some(c) = atom(r, b"chap") {
                refs.extend(c.as_chunks::<4>().0.iter().map(|v| number(v) as usize))
            }
        }
        let Some((mut t, mut s)) = describe(track, scale) else {
            continue;
        };
        s.id = id;
        if t.shape.is_none() {
            t.shape = atom(track, b"tkhd").and_then(|h| stretch(h, header))
        }
        if let Some(e) = atom(b, b"mvex").and_then(|e| {
            atoms(e)
                .filter(|(k, _)| *k == b"trex")
                .find(|(_, d)| be(d, 4) == Some(id))
        }) {
            s.extends = [
                be(e.1, 12).unwrap_or(0),
                be(e.1, 16).unwrap_or(0),
                be(e.1, 20).unwrap_or(0),
            ]
        }
        let table = atom(track, b"mdia")
            .and_then(|m| atom(m, b"minf"))
            .and_then(|m| atom(m, b"stbl"));
        if let Some(table) = table
            && samples(&mut t, &s, table).is_none()
            && !fragmented
        {
            layout.damaged = true
        }
        if let Some(edits) = atom(track, b"edts").and_then(|e| atom(e, b"elst")) {
            limits(&mut t, &s, edits, scale);
            if fragmented {
                // The edit list was written before the fragments.
                t.end = f64::INFINITY
            }
        }
        // Fragments without a time of their own follow the samples here.
        if let Some(times) = table.and_then(|t| atom(t, b"stts")) {
            let count = be(times, 4).unwrap_or(0);
            let runs = times.get(8..).unwrap_or_default().as_chunks::<8>().0.iter();
            s.clock = runs
                .take(count)
                .map(|r| number(&r[..4]).saturating_mul(number(&r[4..])))
                .fold(0, u64::saturating_add)
        }
        let priming = priming(b).filter(|_| t.codec == Codec::Aac && s.shift == 0.);
        if let Some((skip, padding)) = priming {
            let rate = t.rate.max(1) as f64;
            t.skip = skip as f64 / rate;
            for p in &mut t.packets {
                p.time -= t.skip
            }
            // The padding can be longer than a packet.
            if let Some(p) = t.packets.last().filter(|_| !fragmented) {
                t.end = p.time + p.length as f64 - padding as f64 / rate
            }
        }
        layout.tracks.push(t);
        states.push(s);
    }
    // Chapter titles kept as a text track are not subtitles.
    for (t, s) in layout.tracks.iter_mut().zip(states.iter()) {
        if refs.contains(&s.id) && !t.codec.video() {
            t.codec = Codec::Other("Chapters".into())
        } else if refs.contains(&s.id) {
            t.codec = Codec::Other("Chapter pictures".into())
        }
    }
    (!layout.tracks.is_empty()).then_some(())
}
/// Encoder names, titles and other text in the user data of a movie.
fn details(layout: &mut Layout, b: &[u8]) {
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
fn priming(b: &[u8]) -> Option<(usize, usize)> {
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
fn describe(track: &[u8], movie: f64) -> Option<(Track, State)> {
    let mdia = atom(track, b"mdia")?;
    let head = atom(mdia, b"mdhd")?;
    let new = *head.first()? == 1;
    let scale = be(head, if new { 20 } else { 12 }).filter(|&s| s > 0)? as f64;
    let handler = atom(mdia, b"hdlr")?.get(8..12)?;
    let table = atom(atom(mdia, b"minf")?, b"stbl")?;
    let entries: Vec<_> = atoms(atom(table, b"stsd")?.get(8..)?).collect();
    let &(name, entry) = entries.first()?;
    let mut t = match handler {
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
    };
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
            let (Some(a), Some(n), Some(id)) = (
                be(map, 8 + 12 * i),
                be(map, 12 + 12 * i),
                be(map, 16 + 12 * i),
            ) else {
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
    if let Some(h) = atom(track, b"tkhd")
        && let Some(m) = h.get(if h[0] == 1 { 52 } else { 40 }..)
        && let (Some(a), Some(b)) = (be(m, 0), be(m, 4))
    {
        t.rotation = match (a as i32 >> 16, b as i32 >> 16) {
            (0, 1) => 90,
            (-1, 0) => 180,
            (0, -1) => 270,
            _ => 0,
        }
    }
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
    let state = State {
        id: 0,
        scale,
        shift,
        clock: 0,
        extends: [0; 3],
    };
    Some((t, state))
}
/// Codec and size from a description of pictures.
pub fn picture(name: &[u8], entry: &[u8]) -> Option<Track> {
    let extra = entry.get(78..).unwrap_or_default();
    let mut name = name;
    // Protected media keeps the original name in a description.
    if name == b"encv" {
        name = atom(extra, b"sinf").and_then(|s| atom(s, b"frma"))?;
        return Some(Track::new(
            Codec::Other(format!("Encrypted video ({})", text(name))),
            text(name),
        ));
    }
    let (codec, private): (_, Option<&[u8]>) = match name {
        b"avc1" | b"avc2" | b"avc3" | b"avc4" | b"dva1" | b"dvav" | b"ai5p" | b"ai5q" | b"ai52"
        | b"ai53" | b"ai55" | b"ai56" | b"ai1p" | b"ai1q" | b"ai12" | b"ai13" | b"ai15"
        | b"ai16" | b"xalg" => (Codec::Avc, atom(extra, b"avcC")),
        b"apcn" | b"apch" | b"apcs" | b"apco" | b"ap4h" | b"ap4x" => (Codec::Prores, Some(name)),
        b"AVdn" | b"AVdh" | b"AVDN" | b"AVDH" => (Codec::Dnx, None),
        b"dvh1" if atom(extra, b"hvcC").is_none() => (Codec::Dv, None),
        b"dvc " | b"dvcp" | b"dvcs" | b"dvpp" | b"dvlp" | b"dvl " | b"dv5n" | b"dv5p" | b"dvhq"
        | b"dvhp" | b"dvh2" | b"dvh3" | b"dvh4" | b"dvh5" | b"dvh6" | b"AVdv" | b"AVd1"
        | b"dvsd" | b"dv25" | b"dv50" | b"DV10" => (Codec::Dv, None),
        b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" | b"hvc2" => (Codec::Hevc, atom(extra, b"hvcC")),
        b"VP6F" | b"FLV4" => (Codec::Vp6(Form::Flash), None),
        b"VP6A" => (Codec::Vp6(Form::Alpha), None),
        b"vvc1" | b"vvi1" => (Codec::Vvc, atom(extra, b"vvcC").and_then(|c| c.get(4..))),
        b"vp08" => (Codec::Vp8, None),
        b"vp09" => (Codec::Vp9, None),
        b"av01" | b"dav1" => (Codec::Av1, atom(extra, b"av1C").and_then(|c| c.get(4..))),
        b"jpeg" | b"mjpa" | b"mjpb" | b"mjpg" | b"MJPG" | b"AVDJ" | b"dmb1" => (Codec::Jpeg, None),
        b"mp4v" => match esds(extra) {
            Some((0x60..=0x65 | 0x6a, _)) => (Codec::Mpeg, None),
            Some((0x6c, _)) => (Codec::Jpeg, None),
            Some((0x6e, _)) => (Codec::Other("PNG".into()), None),
            _ => (Codec::Mpeg4(Flavour::Mpeg4(*b"MP4V")), None),
        },
        b"DIVX" | b"DX50" | b"XVID" | b"3IV2" | b"FMP4" => {
            (Codec::Mpeg4(Flavour::Mpeg4(name.try_into().unwrap())), None)
        }
        b"DIV3" | b"3IVD" => (Codec::Mpeg4(Flavour::Microsoft(3)), None),
        b"s263" | b"h263" | b"H263" => (Codec::Mpeg4(Flavour::H263(*b"S263")), None),
        b"mp2v" | b"mpg2" | b"mp1v" | b"m2v1" | b"mx5n" | b"mx5p" | b"mx4n" | b"mx4p" | b"mx3n"
        | b"mx3p" => (Codec::Mpeg, None),
        _ if name.starts_with(b"xdv") || name.starts_with(b"xd5") || name.starts_with(b"hdv") => {
            (Codec::Mpeg, None)
        }
        b"vc-1" => (Codec::Vc1, atom(extra, b"dvc1").and_then(|c| c.get(7..))),
        b"2vuy" | b"UYVY" | b"yuv2" | b"yuvs" | b"YUY2" | b"yv12" | b"YV12" | b"I420" | b"j420"
        | b"v210" => (Codec::Raw(name.try_into().unwrap()), None),
        b"FFV1" => (Codec::Ffv1, atom(extra, b"glbl")),
        b"HFYU" | b"FFVH" => (Codec::Huff, atom(extra, b"glbl")),
        b"raw " => (Codec::Raw(*b"raw "), None),
        _ => {
            let title = match name {
                b"aprn" | b"aprh" => "Apple ProRes RAW",
                b"SVQ1" | b"SVQ3" => "Sorenson Video",
                b"cvid" => "Cinepak",
                b"rle " => "QuickTime Animation",
                b"png " => "PNG",
                b"vvc1" | b"vvi1" => "H.266 / VVC",
                b"CFHD" => "GoPro CineForm",
                b"mp4a" => "Audio",
                _ => "Unknown video",
            };
            (Codec::Other(title.into()), None)
        }
    };
    let mut t = Track::new(codec, text(name));
    t.private = private.unwrap_or_default().to_vec();
    if let (Codec::Mpeg4(Flavour::Mpeg4(_)), Some((_, config))) = (&t.codec, esds(extra)) {
        t.private = config
    }
    if t.codec == Codec::Avc && t.private.is_empty() && name.starts_with(b"ai") {
        // AVC-Intra of class 50 or 100 without its parameter sets.
        let class = if name[2] == b'5' { 50 } else { 100 };
        let fields = matches!(name[3], b'5' | b'6');
        t.private = mxf::intra(class, word(entry, 26).unwrap_or(0), fields)
    }
    // Without a configuration the packets carry their own parameters.
    t.size = [word(entry, 24).unwrap_or(0), word(entry, 26).unwrap_or(0)];
    t.bits = word(entry, 74).unwrap_or(0);
    if let Some(n) = entry.get(42..74) {
        let n = &n[1..][..(n[0] as usize).min(31)];
        t.name = text(n)
    }
    if let Some(c) = atom(extra, b"colr")
        && matches!(c.get(..4), Some(b"nclx" | b"nclc"))
        && c.len() >= 10
    {
        t.signal = Some(Signal {
            primaries: word(c, 4)?,
            transfer: word(c, 6)?,
            matrix: word(c, 8)?,
            full: c.get(10).is_some_and(|v| v & 128 != 0),
        })
    }
    if let Some(p) = atom(extra, b"pasp")
        && let (Some(a), Some(b)) = (be(p, 0), be(p, 4))
        && a > 0
        && b > 0
    {
        t.shape = Some(a as f64 / b as f64)
    }
    if let Some(range) = atom(extra, b"ACLR").and_then(|c| be(c, 8)) {
        // Avid only tells whether black and white are 0 and 255.
        t.signal.get_or_insert_default().full = range == 2
    }
    t.interlaced = atom(extra, b"fiel").and_then(|f| f.first()) == Some(&2);
    Some(t)
}
/// Object type and decoder configuration of an elementary stream descriptor.
fn esds(extra: &[u8]) -> Option<(u8, Vec<u8>)> {
    fn descriptor(data: &[u8], tag: u8) -> Option<&[u8]> {
        if *data.first()? != tag {
            return None;
        }
        let mut len = 0;
        for i in 1..=4 {
            let v = *data.get(i)?;
            len = len * 128 + (v & 127) as usize;
            if v & 128 == 0 {
                return data.get(i + 1..data.len().min(i + 1 + len));
            }
        }
        None
    }
    let es = descriptor(atom(extra, b"esds")?.get(4..)?, 3)?;
    let flags = *es.get(2)?;
    let mut at = 3;
    if flags & 128 != 0 {
        at += 2
    }
    if flags & 64 != 0 {
        at += 1 + *es.get(at)? as usize
    }
    if flags & 32 != 0 {
        at += 2
    }
    let dec = descriptor(es.get(at..)?, 4)?;
    let private = dec.get(13..).and_then(|d| descriptor(d, 5));
    Some((*dec.first()?, private.unwrap_or_default().to_vec()))
}
fn sound(name: &[u8], entry: &[u8]) -> Option<Track> {
    let version = word(entry, 8)?;
    let mut channels = word(entry, 16)?;
    let mut bits = word(entry, 18)?;
    let mut rate = be(entry, 24)? >> 16;
    let mut flags = None;
    let extra = match version {
        1 => 44,
        2 => {
            rate = f64::from_bits(long(entry, 32)?) as usize;
            channels = be(entry, 40)?;
            bits = be(entry, 48)?;
            flags = Some(be(entry, 52)?);
            64
        }
        _ => 28,
    };
    let mut extra = entry.get(extra..).unwrap_or_default();
    // QuickTime wraps decoder information once more.
    let wave = atom(extra, b"wave");
    let little = |b: Option<&[u8]>| {
        b.and_then(|b| atom(b, b"enda"))
            .is_some_and(|e| e.ends_with(&[1]))
    };
    let is_little = little(wave) || little(Some(extra));
    if let Some(w) = wave
        && (atom(w, b"esds").is_some() || atom(w, b"alac").is_some())
    {
        extra = w
    }
    if name == b"enca" {
        let name = atom(extra, b"sinf").and_then(|s| atom(s, b"frma"))?;
        return Some(Track::new(
            Codec::Other(format!("Encrypted audio ({})", text(name))),
            text(name),
        ));
    }
    let mut t = Track::new(Codec::Pcm, text(name));
    // QuickTime names a WAVE format by its tag.
    let tag = if name.starts_with(b"ms") || name.starts_with(&[0, 0]) {
        word(name, 2)
    } else {
        None
    };
    let mut pcm = |tag, bits: usize, big| {
        t.pcm = pcm::Format::new(rate, bits, tag, big, mix::wave_order(channels));
        Codec::Pcm
    };
    t.codec = match name {
        b"mp4a" => match esds(extra) {
            Some((0x40 | 0x66..=0x68, config)) => {
                t.private = config;
                Codec::Aac
            }
            Some((0x69 | 0x6b, _)) => Codec::Mpa,
            Some((0xa5 | 0xa6, _)) => Codec::Dolby,
            Some((0xa9..=0xac, _)) => Codec::Dts,
            Some((0xdd, _)) => Codec::Other("Vorbis in MP4".into()),
            _ => Codec::Other("MPEG-4 audio".into()),
        },
        b".mp3" | b"mp3 " | b".mp2" | b".mp1" => Codec::Mpa,
        b"ac-3" | b"sac3" | b"ec-3" => Codec::Dolby,
        b"Opus" => {
            let d = atom(extra, b"dOps")?;
            // The same fields as an Ogg header, but big endian.
            let mut head = b"OpusHead\x01".to_vec();
            head.push(*d.get(1)?);
            for r in [2..4, 4..8, 8..10] {
                head.extend(d.get(r)?.iter().rev())
            }
            head.extend(d.get(10..)?);
            t.private = head;
            Codec::Opus
        }
        b"fLaC" => {
            t.private = atom(extra, b"dfLa")?.get(8..)?.to_vec();
            Codec::Flac
        }
        b"alac" => {
            t.private = atom(extra, b"alac")?.to_vec();
            Codec::Alac
        }
        b"dtsc" | b"dtsh" | b"dtsl" | b"dtse" | b"DTS " => Codec::Dts,
        b"mlpa" => Codec::Other("Dolby TrueHD".into()),
        b"samr" | b"sawb" => Codec::Other("AMR".into()),
        b"QDM2" | b"QDMC" => Codec::Other("QDesign Music".into()),
        b"twos" => pcm(1, bits, true),
        b"sowt" => pcm(1, bits, false),
        b"raw " | b"NONE" if bits == 8 => {
            // Unsigned bytes are what little-endian 8 bit means.
            pcm(1, 8, false)
        }
        b"raw " | b"NONE" => pcm(1, bits, true),
        b"in24" => pcm(1, 24, !is_little),
        b"in32" => pcm(1, 32, !is_little),
        b"fl32" => pcm(3, 32, !is_little),
        b"fl64" => pcm(3, 64, !is_little),
        b"ulaw" => pcm(7, 8, true),
        b"alaw" => pcm(6, 8, true),
        b"lpcm" => {
            let f = flags.unwrap_or(12);
            pcm(if f & 1 != 0 { 3 } else { 1 }, bits, f & 2 != 0)
        }
        // ISO 23003-5 states size and byte order in a box of its own.
        b"ipcm" | b"fpcm" => {
            let c = atom(extra, b"pcmC")?;
            let kind = if name == b"fpcm" { 3 } else { 1 };
            pcm(kind, *c.get(5)? as usize, *c.get(4)? & 1 == 0)
        }
        b"ima4" => {
            t.pcm = pcm::Format::quicktime(rate, mix::wave_order(channels));
            Codec::Pcm
        }
        _ => match (tag, wave.and_then(|w| atom(w, name))) {
            (Some(0x55 | 0x50), _) => Codec::Mpa,
            (Some(0x2000), _) => Codec::Dolby,
            (Some(0x2001), _) => Codec::Dts,
            (Some(_), Some(f)) => {
                t.pcm = wave_format(f).and_then(|_| pcm::Format::wave(f));
                Codec::Pcm
            }
            _ => Codec::Other("Unknown audio".into()),
        },
    };
    if t.codec == Codec::Pcm && t.pcm.is_none() {
        t.codec = Codec::Other("Unusual PCM".into())
    }
    t.rate = rate;
    t.channels = channels;
    t.bits = if t.codec == Codec::Pcm { bits } else { 0 };
    Some(t)
}
/// Packets from the sample tables.
fn samples(t: &mut Track, s: &State, table: &[u8]) -> Option<()> {
    let (offsets, wide) = match atom(table, b"stco") {
        Some(d) => (d, false),
        None => (atom(table, b"co64")?, true),
    };
    let map = atom(table, b"stsc")?;
    let times = atom(table, b"stts").unwrap_or_default();
    let shifts = atom(table, b"ctts");
    let sizes = atom(table, b"stsz");
    let compact = atom(table, b"stz2");
    let (fixed, count) = match (sizes, compact) {
        (Some(s), _) => (be(s, 4)?, be(s, 8)?),
        (_, Some(s)) => (0, be(s, 8)?),
        _ => return None,
    };
    let size = |i: usize| -> Option<usize> {
        if fixed != 0 {
            return Some(fixed);
        }
        if let Some(s) = sizes {
            return be(s, 12 + i * 4);
        }
        let s = compact?;
        Some(match s[7] {
            4 => (*s.get(12 + i / 2)? >> if i % 2 == 0 { 4 } else { 0 } & 15) as usize,
            8 => *s.get(12 + i)? as usize,
            _ => word(s, 12 + 2 * i)?,
        })
    };
    // Runs of durations and of composition offsets, consumed in step.
    let mut clock = 0i64;
    let (mut run, mut left, mut delta) = (0, 0usize, 1i64);
    let (mut other, mut rest, mut shift) = (0, 0usize, 0i64);
    let mut next = |n: usize| {
        let start = clock;
        let mut n = n;
        while n > 0 {
            while left == 0 {
                match (be(times, 8 + 8 * run), be(times, 12 + 8 * run)) {
                    (Some(c), Some(d)) => {
                        left = c;
                        // A negative step is a repair by some editors.
                        delta = (d as u32 as i32 as i64).max(0);
                        run += 1
                    }
                    _ => left = usize::MAX,
                }
            }
            let k = n.min(left);
            clock += k as i64 * delta;
            left -= k;
            n -= k
        }
        if let Some(c) = shifts {
            while rest == 0 {
                match (be(c, 8 + 8 * other), be(c, 12 + 8 * other)) {
                    (Some(n), Some(v)) => {
                        rest = n;
                        shift = v as u32 as i32 as i64;
                        other += 1
                    }
                    _ => {
                        rest = usize::MAX;
                        shift = 0
                    }
                }
            }
            rest -= 1
        }
        (start + shift, clock - start)
    };
    let unit = t.pcm.as_ref().map(|p| (p.stride, p.unit));
    if t.codec == Codec::Pcm && unit.is_none() || count == 0 && fixed == 0 {
        return (count == 0).then_some(());
    }
    let limit = COUNT;
    let mut done = 0;
    let mut run = 0;
    let chunks = be(offsets, 4)?;
    for chunk in 1..=chunks {
        if chunk % 4096 == 0 {
            index::active()?
        }
        while run + 1 < be(map, 4)? && be(map, 20 + run * 12)? <= chunk {
            run += 1
        }
        let mut pos = if wide {
            long(offsets, 8 * chunk)?
        } else {
            be(offsets, 4 + 4 * chunk)? as u64
        };
        let n = be(map, 12 + run * 12)?.min(count - done);
        if let Some((stride, unit)) = unit {
            // Single sample frames are gathered into larger packets.
            let mut left = n;
            while left > 0 {
                let k = left.min((16384 / unit).max(1) * unit);
                let bytes = k / unit * stride;
                let (a, _) = next(k);
                if bytes == 0 {
                    break;
                }
                let mut p = Packet::new(pos, bytes, a as f64 / s.scale + s.shift);
                p.key = true;
                p.length = k as f32 / t.rate.max(1) as f32;
                t.packets.push(p);
                pos += bytes as u64;
                left -= k
            }
            done += n;
            continue;
        }
        for i in done..done + n {
            let size = size(i)?;
            let (a, d) = next(1);
            if t.packets.len() >= limit {
                return None;
            }
            let mut p = Packet::new(pos, size, a as f64 / s.scale + s.shift);
            p.length = (d as f64 / s.scale) as f32;
            p.key = true;
            t.packets.push(p);
            pos = pos.checked_add(size as u64)?
        }
        done += n
    }
    if let Some(sync) = atom(table, b"stss")
        && !t.codec.intra()
        && t.codec.video()
    {
        for p in &mut t.packets {
            p.key = false
        }
        for k in sync.get(8..)?.as_chunks::<4>().0.iter().take(be(sync, 4)?) {
            if let Some(p) = t.packets.get_mut((number(k) as usize).wrapping_sub(1)) {
                p.key = true
            }
        }
    }
    // Open random access points marked by grouping only are left unused.
    Some(())
}
/// Apply the ends of an edit list. Only a single range is honoured.
fn limits(t: &mut Track, s: &State, e: &[u8], movie: f64) {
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
fn fragment(
    layout: &mut Layout,
    states: &mut [State],
    data: &[u8],
    pos: u64,
    len: u64,
) -> Option<()> {
    let mut implicit = pos;
    for (_, traf) in atoms(data).filter(|v| v.0 == b"traf") {
        let tf = atom(traf, b"tfhd")?;
        let flags = be(tf, 0)? & 0xffffff;
        let id = be(tf, 4)?;
        let mut i = 8;
        let mut take = |bit: usize, width: usize| -> Option<Option<u64>> {
            if flags & bit == 0 {
                return Some(None);
            }
            i += width;
            Some(Some(number(tf.get(i - width..i)?)))
        };
        let base = take(1, 8)?;
        take(2, 4)?;
        let base = base.unwrap_or(if flags & 0x20000 != 0 { pos } else { implicit });
        let k = states.iter().position(|s| s.id == id);
        let Some(k) = k else {
            continue;
        };
        let (s, t) = (&mut states[k], &mut layout.tracks[k]);
        let duration = take(8, 4)?.unwrap_or(s.extends[0] as u64);
        let bytes = take(16, 4)?.unwrap_or(s.extends[1] as u64);
        let usual = take(32, 4)?.unwrap_or(s.extends[2] as u64);
        if let Some(dt) = atom(traf, b"tfdt") {
            s.clock = if *dt.first()? == 1 {
                long(dt, 4)?
            } else {
                be(dt, 4)? as u64
            }
        }
        let mut offset = base;
        for (_, run) in atoms(traf).filter(|v| v.0 == b"trun") {
            let flags = be(run, 0)? & 0xffffff;
            let count = be(run, 4)?;
            if count + t.packets.len() > COUNT {
                return None;
            }
            let mut i = 8;
            let mut take = |bit: usize| -> Option<Option<usize>> {
                if flags & bit == 0 {
                    return Some(None);
                }
                i += 4;
                Some(Some(be(run, i - 4)?))
            };
            if let Some(v) = take(1)? {
                offset = base.checked_add_signed(v as u32 as i32 as i64)?
            }
            let first = take(4)?;
            for j in 0..count {
                let d = take(256)?.map_or(duration, |v| v as u64);
                let n = take(512)?.unwrap_or(bytes as usize);
                let f = take(1024)?.unwrap_or(match first {
                    Some(f) if j == 0 => f,
                    _ => usual as usize,
                });
                let shift = take(2048)?.unwrap_or(0) as u32 as i32 as i64;
                if n > 0 && offset < len {
                    let time = (s.clock as i64 + shift) as f64 / s.scale + s.shift;
                    let mut p = Packet::new(offset, n, time);
                    p.length = (d as f64 / s.scale) as f32;
                    p.key = f & 0x10000 == 0;
                    if let Some(f) = &t.pcm {
                        p.length = (n / f.stride * f.unit) as f32 / t.rate.max(1) as f32
                    }
                    t.packets.push(p);
                }
                offset = offset.checked_add(n as u64)?;
                s.clock = s.clock.checked_add(d)?
            }
        }
        implicit = offset
    }
    Some(())
}
fn captions(input: &mut Input, layout: &mut Layout) {
    let mut budget = 16usize << 20;
    for t in layout.tracks.iter_mut().filter(|t| t.codec == Codec::Text) {
        for p in &t.packets {
            let n = p.size as usize;
            if n > budget || index::active().is_none() {
                break;
            }
            budget -= n;
            if let Some(b) = input.get(p.pos, n)
                && let Some(n) = word(b, 0)
                && n > 0
                && let Some(b) = b.get(2..2 + n)
            {
                t.cues.push((
                    p.time,
                    p.time + p.length as f64,
                    String::from_utf8_lossy(b).into_owned(),
                ))
            }
        }
    }
}
/// Without an index only video that carries its own parameters can be found
/// in the media data, H.264 or H.265 with length prefixes.
fn salvage(input: &mut Input, boxes: &[Element], mut layout: Layout) -> Option<Layout> {
    let body = boxes.iter().find(|b| &b.kind == b"mdat")?;
    let t = frames::lengths(input, body.body, body.end)?;
    layout.damaged = true;
    layout.tracks.push(t);
    Some(layout)
}
