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
fn padded(x: &str, number: u64) -> Option<String> {
    let width = x
        .strip_prefix("Number%0")?
        .strip_suffix('d')?
        .parse::<usize>()
        .ok()?;
    if width > 20 {
        return None;
    }
    Some(format!("{number:0width$}"))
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
            x => out.push_str(&padded(x, number)?),
        }
        if out.len() > 8192 {
            return None;
        }
    }
    out.push_str(rest);
    Some(out.replace("&amp;", "&"))
}

fn segment_list(s: &str, urls: &mut Vec<String>) -> Option<()> {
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
    Some(())
}

fn timeline(source: &str, head: &str, urls: &mut Vec<String>) -> Option<()> {
    let template = source.split_once("<SegmentTemplate")?.1;
    let (tag, remaining) = template.split_once('>')?;
    let mut num: u64 = attr(tag, "startNumber").unwrap_or("1").parse().ok()?;
    urls.push(expand(attr(tag, "initialization")?, head, 0, num)?);
    let pattern = attr(tag, "media")?;
    let entries = remaining
        .split_once("<SegmentTimeline>")?
        .1
        .split_once("</SegmentTimeline>")?
        .0;
    let mut time = 0;
    for s in entries.split("<S ").skip(1) {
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
    Some(())
}

fn representation(set: &str, head: &str, body: &str, urls: &mut Vec<String>) -> Option<()> {
    let body = body.split_once("</Representation>").map_or(body, |v| v.0);
    let set_header = set.split("<Representation ").next()?;
    let source = if body.contains("<Segment") {
        body
    } else {
        set_header
    };
    if let Some((_, s)) = source.split_once("<SegmentList") {
        segment_list(s, urls)
    } else {
        timeline(source, head, urls)
    }
}
fn slot(set: &str, head: &str) -> Option<usize> {
    let codec = attr(head, "codecs").or_else(|| attr(set.split_once('>')?.0, "codecs"))?;
    ["avc", "mp4a"]
        .iter()
        .position(|prefix| codec.starts_with(*prefix))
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
            let Some(slot) = slot(set, head) else {
                continue;
            };
            if seen[slot] {
                continue;
            }
            representation(set, head, body, &mut urls)?;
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

#[test]
fn inherited_timelines_and_explicit_lists_choose_one_track_per_kind() {
    let mpd = MANIFEST;
    assert_eq!(
        manifest(mpd).unwrap(),
        [
            "main.init",
            "3-04.m4s",
            "8-05.m4s",
            "13-06.m4s",
            "a.init",
            "a?a=1&b=2"
        ]
    );
    assert!(manifest(&mpd.replace("d=\"5\"", "d=\"0\"")).is_none());
    assert!(manifest(&mpd.replace("r=\"1\"", "r=\"10000\"")).is_none());
    assert!(manifest(&mpd.replace("media=\"a?", "mediaRange=\"1-2\" media=\"a?")).is_none());
}

#[cfg(test)]
const MANIFEST: &str = r#"<MPD><Period>
    <AdaptationSet codecs="avc1">
        <SegmentTemplate initialization="$RepresentationID$.init"
          startNumber="4" media="$Time$-$Number%02d$.m4s">
            <SegmentTimeline><S t="3" d="5" r="1"/><S d="8"/></SegmentTimeline>
        </SegmentTemplate>
        <Representation id="main"></Representation>
        <Representation id="other"></Representation>
    </AdaptationSet>
    <AdaptationSet><Representation codecs="mp4a">
        <SegmentList>
           <Initialization sourceURL="a.init"/>
           <SegmentURL media="a?a=1&amp;b=2"/>
        </SegmentList>
    </Representation></AdaptationSet>
    </Period></MPD>"#;
