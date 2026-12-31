//! Connect package descriptions to streams and read creator and time code metadata.
use super::*;
/// Connect the tracks with what the file holds of them.
pub(super) fn entries(f: &Found) -> Vec<Entry<'_>> {
    let mut out: Vec<Entry> = vec![];
    let mut packages: Vec<_> = f.sets.iter().filter(|s| s.1.kind == 0x37).collect();
    packages.sort_by_key(|p| p.0);
    for (_, package) in packages.into_iter().take(LIST) {
        package_tracks(f, package, &mut out)
    }
    // What the metadata does not mention, or everything without metadata.
    for (i, s) in f.streams.iter().enumerate() {
        if !out.iter().any(|e| e.stream == i) && matches!(s.class(), 'v' | 'a') {
            out.push(Entry {
                about: None,
                stream: i,
                rate: f.rate,
                origin: 0.,
                duration: 0.,
                name: String::new(),
            })
        }
    }
    out.sort_by_key(|e| e.stream);
    out
}

fn package_tracks<'a>(f: &'a Found, package: &Set, out: &mut Vec<Entry<'a>>) {
    let find = |id: &[u8]| f.sets.get(id);
    let Some(root) = package.get(0x4701).and_then(find) else {
        return;
    };
    let parts: Vec<&Set> = root.list(0x3f01).into_iter().filter_map(find).collect();
    let parts = if parts.is_empty() { vec![root] } else { parts };
    let held = f
        .sets
        .values()
        .find(|s| s.kind == 0x23 && s.get(0x2701) == package.get(0x4401));
    let container = held.and_then(|s| s.word(0x3f07));
    for track in package.list(0x4403).into_iter().filter_map(find) {
        let id = track.word(0x4801);
        let number = track.word(0x4804).unwrap_or(0) as u32;
        let part = parts
            .iter()
            .find(|p| p.word(0x3006).is_some_and(|n| Some(n) == id))
            .or(parts.first().filter(|_| parts.len() == 1));

        let Some(stream) = matching(f, container, number, part.copied()) else {
            continue;
        };
        if out.iter().any(|e| e.stream == stream) {
            continue;
        }

        out.push(descriptor(f, track, part.copied(), stream))
    }
}
fn matching(f: &Found, container: Option<usize>, number: u32, part: Option<&Set>) -> Option<usize> {
    let class = part.map_or('?', |p| {
        if p.get(0x3203).is_some() {
            'v'
        } else if p.get(0x3d03).is_some() {
            'a'
        } else {
            'd'
        }
    });
    let fits = |s: &Stream| container.is_none_or(|c| c == s.container);
    let mut streams = f.streams.iter().enumerate().filter(|(_, s)| fits(s));
    // Some writers leave the number out.
    let stream = streams
        .clone()
        .find(|(_, s)| !s.secret && number > 0 && s.number() == number)
        .or_else(|| {
            let same = streams.clone().filter(|(_, s)| s.class() == class);
            let alone = same.count() == 1;
            streams.find(|(_, s)| alone && s.class() == class)
        });

    stream.map(|(i, _)| i)
}
fn descriptor<'a>(f: &Found, track: &Set, part: Option<&'a Set>, stream: usize) -> Entry<'a> {
    let find = |id: &[u8]| f.sets.get(id);
    let sequence = track.get(0x4803).and_then(find);
    let units = |s: Option<&Set>| s.and_then(|s| s.long(0x0202)).filter(|&n| n > 0);
    let units = units(sequence).or(part.and_then(|p| p.long(0x3002)));
    let rate = track.ratio(0x4b01).unwrap_or(0.);
    let units = units.filter(|n| (1..1 << 40).contains(n)).unwrap_or(0);
    let origin = track.long(0x4b02).filter(|n| (1..1000).contains(n));
    Entry {
        about: part,
        stream,
        rate,
        origin: origin.unwrap_or(0) as f64,
        duration: if rate > 0. { units as f64 / rate } else { 0. },
        name: track.text(0x4802),
    }
}

/// What made the file, and its time code.
pub(super) fn describe(layout: &mut Layout, f: &Found) {
    tools(layout, f);
    let mut packages: Vec<_> = f.sets.iter().filter(|s| s.1.kind == 0x36).collect();
    packages.sort_by_key(|p| p.0);
    for (_, p) in packages {
        layout.tag("Clip name", p.text(0x4402));
        let find = |id: &[u8]| f.sets.get(id);
        let codes = p.list(0x4403).into_iter().filter_map(find);
        let codes = codes.filter_map(|t| t.get(0x4803).and_then(find));
        let mut codes = codes.flat_map(|s| s.list(0x1001)).filter_map(find);
        if let Some(c) = codes.find(|c| c.kind == 0x14)
            && let (Some(start), Some(base)) = (c.long(0x1501), c.word(0x1502))
        {
            let drop = c.word(0x1503) == Some(1);
            layout.tag("Time code", timecode(start.max(0) as u64, base, drop))
        }
    }
}
fn tools(layout: &mut Layout, f: &Found) {
    let makers = f.makers.first().into_iter().chain(f.makers.last());
    for (i, s) in makers.filter_map(|id| f.sets.get(id)).enumerate() {
        let list = [0x3c01, 0x3c02, 0x3c04].map(|tag| s.text(tag));
        let list: Vec<_> = list.iter().map(|s| s.trim()).collect();
        let name = if i == 0 {
            "Software"
        } else {
            "Modified with tool"
        };
        let text = list.join(" ");
        if !layout.tags.iter().any(|t| t.1 == text.trim()) {
            layout.tag(name, text.trim())
        }
    }
}
pub(super) fn timecode(mut frame: u64, base: usize, drop: bool) -> String {
    let base = base.clamp(1, 1000) as u64;
    if drop && base.is_multiple_of(30) {
        // Two numbers are left out every minute except every tenth.
        let skip = base / 15;
        let (ten, one) = (base * 600 - 9 * skip, base * 60 - skip);
        let (tens, rest) = (frame / ten, frame % ten);
        let ones = rest.saturating_sub(skip) / one;
        frame += tens * 9 * skip + ones * skip
    }
    let second = frame / base;
    let mark = if drop { ';' } else { ':' };
    let (h, m, s, f) = (
        second / 3600 % 24,
        second / 60 % 60,
        second % 60,
        frame % base,
    );
    format!("{h:02}:{m:02}:{s:02}{mark}{f:02}")
}
