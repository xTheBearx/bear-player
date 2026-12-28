// Static, single-period MPEG-DASH manifests. Parse only the supported
// element and attribute vocabulary. Never resolve external XML entities.
use super::*;
fn attr<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    for value in tag.split_ascii_whitespace() {
        if let Some(s) = value.strip_prefix(key).and_then(|s| s.strip_prefix('=')) {
            let q = s.chars().next()?;
            if matches!(q, '"' | '\'') {
                return s[1..].split_once(q).map(|v| v.0);
            }
        }
    }
    None
}
fn expand(pattern: &str, rep: &str, time: u64, number: u64) -> Option<String> {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some((literal, t)) = rest.split_once('$') {
        let (field, r) = t.split_once('$')?;
        rest = r;
        out.push_str(literal);
        match field {
            "" => out.push('$'),
            "RepresentationID" => out.push_str(attr(rep, "id")?),
            "Bandwidth" => out.push_str(attr(rep, "bandwidth")?),
            "Time" => out.push_str(&time.to_string()),
            "Number" => out.push_str(&number.to_string()),
            x => {
                let width = x
                    .strip_prefix("Number%0")?
                    .strip_suffix('d')?
                    .parse::<usize>()
                    .ok()?;
                if width > 20 {
                    return None;
                }
                out.push_str(&format!("{number:0width$}"));
            }
        }
        if out.len() > 8192 {
            return None;
        }
    }
    out.push_str(rest);
    Some(out.replace("&amp;", "&"))
}
fn manifest(text: &str) -> Option<Vec<String>> {
    if text.contains("<!DOCTYPE")
        || text.contains("<ContentProtection")
        || text.matches("<Period").count() != 1
        || !text.contains("<MPD")
    {
        return None;
    }
    let mut urls = vec![];
    let mut seen = [false; 2];
    for set in text.split("<AdaptationSet").skip(1) {
        let set = set.split_once("</AdaptationSet>")?.0;
        for rep in set.split("<Representation ").skip(1) {
            let (head, body) = rep.split_once('>')?;
            let codec = attr(head, "codecs")
                .or_else(|| attr(set.split_once('>')?.0, "codecs"))
                .unwrap_or("");
            let slot = if codec.starts_with("avc") {
                0
            } else if codec.starts_with("mp4a") {
                1
            } else {
                continue;
            };
            if seen[slot] {
                continue;
            }
            let body = body.split_once("</Representation>").map_or(body, |v| v.0);
            let set_header = set.split("<Representation ").next()?;
            let source = if body.contains("<Segment") {
                body
            } else {
                set_header
            };
            if let Some((_, s)) = source.split_once("<SegmentList") {
                let list = s.split_once("</SegmentList>")?.0;
                let init = list.split_once("<Initialization ")?.1.split_once('>')?.0;
                urls.push(attr(init, "sourceURL")?.replace("&amp;", "&"));
                for seg in list.split("<SegmentURL ").skip(1) {
                    if urls.len() >= 10000 {
                        return None;
                    }
                    let tag = seg.split_once('>')?.0;
                    if attr(tag, "mediaRange").is_some() {
                        return None;
                    }
                    urls.push(attr(tag, "media")?.replace("&amp;", "&"));
                }
            } else {
                let template = source.split_once("<SegmentTemplate")?.1;
                let (tag, remaining) = template.split_once('>')?;
                let mut num = attr(tag, "startNumber")
                    .unwrap_or("1")
                    .parse::<u64>()
                    .ok()?;
                urls.push(expand(attr(tag, "initialization")?, head, 0, num)?);
                let pattern = attr(tag, "media")?;
                let mut time = 0;
                let timeline = remaining
                    .split_once("<SegmentTimeline>")?
                    .1
                    .split_once("</SegmentTimeline>")?
                    .0;
                for s in timeline.split("<S ").skip(1) {
                    let line = s.split_once('>')?.0;
                    if let Some(t) = attr(line, "t") {
                        time = t.parse::<u64>().ok()?
                    }
                    let d = attr(line, "d")?.parse::<u64>().ok()?;
                    let r = attr(line, "r").unwrap_or("0").parse::<usize>().ok()?;
                    if d == 0 || r >= 10000 || urls.len() + r > 10000 {
                        return None;
                    }
                    for _ in 0..=r {
                        urls.push(expand(pattern, head, time, num)?);
                        time = time.checked_add(d)?;
                        num = num.checked_add(1)?;
                    }
                }
            }
            seen[slot] = true;
        }
    }
    (urls.len() > 1).then_some(urls)
}
pub(super) fn fetch(url: &str, file: &mut File, mut limit: u64) -> Result<(), String> {
    let mut xml = vec![];
    Transfer::copy(url, &mut xml, 4 << 20)?;
    let urls = manifest(std::str::from_utf8(&xml).map_err(|_| "Invalid MPD")?)
        .ok_or("Expected a static DASH timeline or segment list with clear AVC or AAC")?;
    for entry in urls {
        limit -= Transfer::copy(&resolve(url, &entry)?, file, limit)?
    }
    Ok(())
}
#[test]
fn expansion() {
    assert_eq!(
        expand(
            "$RepresentationID$/s-$Number%05d$-$Time$.m4s",
            "id=\"5\"",
            10,
            2
        )
        .unwrap(),
        "5/s-00002-10.m4s"
    );
    assert!(expand("$Number%099999999d$", "", 0, 0).is_none());
}
