//! Select a demuxer by the contents and recover timing for incomplete files.
use super::*;
/// Whether parts of a file are missing.
pub(crate) fn holes(path: &std::path::Path) -> Option<bool> {
    let mut input = Input::new(Box::new(crate::system::MediaFile::open(path).ok()?))?;
    Some(Holes::scan(&mut input, false)?.any())
}
/// The description of a file, nothing for unknown formats, or the reason why
/// a known one cannot play.
pub(crate) fn open(input: &mut Input, name: &str, suspect: bool) -> Result<Option<Layout>, String> {
    let holes = Holes::scan(input, suspect).ok_or("Open cancelled")?;
    let head = input.peek(0, 4096).to_vec();
    let extension = name.rsplit('.').next().unwrap_or("");
    let probe = Probe {
        head: &head,
        extension,
        blank: head.iter().all(|&b| b == 0),
    };
    let Some(layout) = probe.container(input, &holes) else {
        return match mp4::parse(input, holes) {
            Some(layout) => Ok(Some(layout)),
            None => {
                index::active().ok_or("Open cancelled")?;
                Err(mp4::reason(input))
            }
        };
    };
    settle(input, layout, holes)
}

struct Probe<'a> {
    head: &'a [u8],
    extension: &'a str,
    blank: bool,
}

impl Probe<'_> {
    fn is(&self, list: &[&str]) -> bool {
        list.iter().any(|e| self.extension.eq_ignore_ascii_case(e))
    }

    /// MP4 consumes the hole map itself. Return control to the caller there.
    fn container(&self, input: &mut Input, holes: &Holes) -> Option<Option<Layout>> {
        let head = self.head;
        Some(
            if head.starts_with(&[26, 69, 223, 163])
                || self.missing(&["mkv", "webm", "mka", "mk3d"])
            {
                mkv::parse(input)
            } else if let Some(layout) =
                raw::digital(input, head, self.is(&["dts", "dtshd", "cpt"]))
            {
                Some(layout)
            } else if head.starts_with(b"FLV") || self.missing(&["flv"]) {
                flv::parse(input)
            } else if head.starts_with(b"DKIF") {
                raw::ivf(input)
            } else if head.starts_with(b"OggS") {
                ogg::parse(input)
            } else {
                return self.movie(input, holes);
            },
        )
    }
    fn missing(&self, extensions: &[&str]) -> bool {
        self.blank && self.is(extensions)
    }
    fn movie(&self, input: &mut Input, holes: &Holes) -> Option<Option<Layout>> {
        let head = self.head;
        Some(
            if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"AVI ")
                || self.missing(&["avi", "divx"])
            {
                avi::parse(input)
            } else if mp4::matches(head)
                || self.missing(&["mp4", "m4v", "mov", "m4a", "3gp", "m4b"])
            {
                return None;
            } else {
                self.stream(input, holes)
            },
        )
    }
    fn stream(&self, input: &mut Input, holes: &Holes) -> Option<Layout> {
        let head = self.head;
        let blank = self.blank;
        if let Some(step) = ts::step(input, blank) {
            ts::transport(input, step)
        } else if head.starts_with(&[0, 0, 1, 0xba])
            || self.missing(&["mpg", "mpeg", "vob", "m2p", "vro"])
        {
            ts::program(input)
        } else if mxf::start(input.peek(0, 1 << 16)).is_some() || self.is(&["mxf"]) {
            mxf::parse(input)
        } else {
            self.camera(input, holes)
        }
    }
    fn camera(&self, input: &mut Input, holes: &Holes) -> Option<Layout> {
        let head = self.head;
        if dv::tape(head).is_some() || self.is(&["dv", "dif"]) {
            dv::parse(input)
        } else if dv::avid(head).is_some() || self.is(&["dnxhd", "dnxhr"]) {
            dv::dnx(input)
        } else if self.is(&["obu"]) || head.starts_with(&[0x12, 0, 0x0a]) {
            raw::obu(input)
        } else {
            self.recover(input, holes)
        }
    }
    fn recover(&self, input: &mut Input, holes: &Holes) -> Option<Layout> {
        let found = match raw::elementary(input, self.head) {
            None if holes.any() => raw::sound(input),
            v => v,
        };
        // Damage may cover the start. The name tells what to look for.
        match found {
            None if self.is(&["ts", "m2ts", "mts", "m2t", "tp", "trp"]) => {
                ts::step(input, true).and_then(|step| ts::transport(input, step))
            }
            None if self.is(&["mpg", "mpeg", "vob", "m2p", "vro"]) => ts::program(input),
            None if self.is(&["mkv", "webm", "mka", "mk3d"]) => mkv::parse(input),
            None if self.is(&["avi", "divx"]) => avi::parse(input),
            None if self.is(&["flv"]) => flv::parse(input),
            v => v,
        }
    }
}

fn settle(input: &Input, layout: Option<Layout>, holes: Holes) -> Result<Option<Layout>, String> {
    index::active().ok_or("Open cancelled")?;
    let lead = holes
        .0
        .first()
        .filter(|r| r.start == 0)
        .map_or(0, |r| r.end);
    let Some(mut layout) = layout else {
        return if lead > 0 {
            Err(START.into())
        } else {
            Ok(None)
        };
    };
    estimate_length(&mut layout, &holes, lead, input.len);
    for r in holes.0 {
        if !layout.padded(&r) {
            layout.damaged = true;
            layout.holes.add(r)
        }
    }
    Ok(Some(layout))
}

fn estimate_length(layout: &mut Layout, holes: &Holes, lead: u64, len: u64) {
    // Streams without an index only show how much is missing at their ends by
    // their average rate.
    let tail = holes.0.last().filter(|r| r.end >= len);
    let tail = tail.map_or(len, |r| r.start);
    if (lead > 0 || tail < len)
        && (!layout.lead || matches!(layout.format, "Ogg" | "OGM"))
        && let Some(t) = layout.tracks.iter().find(|t| !t.packets.is_empty())
    {
        let times = || t.packets.iter().map(|p| p.time).filter(|t| t.is_finite());
        let first = times().fold(f64::MAX, f64::min);
        let span = times().fold(f64::MIN, f64::max) - first;
        if span > 0. && tail > lead {
            let pace = span / (tail - lead) as f64;
            if lead > 0 {
                layout.origin = Some(first - lead as f64 * pace)
            }
            if tail < len {
                layout.duration = len as f64 * pace
            }
        }
    }
}
