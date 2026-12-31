// Give a movie file whose index was never written a new one, and collect what
// is left of a file that was damaged in other ways. The complete file is
// searched for stretches of media data. Their settings come from the file
// itself, from a healthy file of the same camera or program, or from trying
// what fits. The damaged file is only read.
mod avc;
mod boxes;
mod clips;
mod depth;
mod guess;
mod settings;
pub use depth::{RepairConfidence, RepairStats};
pub use depth::{RepairDepth, RepairOptions, RepairResult, repair_with_depth};
pub use depth::{RepairPreview, preview_repair};
mod hdr;
mod hevc;
mod matroska;
mod measure;
mod near;
mod parts;
mod reel;
mod sample;
mod scan;
mod sound;
mod wrap;
use crate::{
    be,
    containers::atom,
    demux::{Codec, Input, Packet, Track, mp4, number},
    index,
};
use parts::{Kind, Part};
use sample::Sample;
use scan::{Map, Shape};
use std::{
    fs::File,
    io::{BufWriter, Write},
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};
/// The new file and what it contains.
type Destination = Result<PathBuf, String>;
type Done = Result<(PathBuf, String), String>;
const STOP: &str = "Repair cancelled";
const NOTHING: &str = "No settings were found that fit. \
                       Choose a healthy file from the same camera or program";

/// The bytes of a unit without those that only keep start codes apart.
fn plain(b: &[u8], out: &mut Vec<u8>) {
    out.clear();
    let mut zeros = 0;
    for &v in b {
        if zeros >= 2 && v == 3 {
            zeros = 0;
            continue;
        }
        zeros = if v == 0 { zeros + 1 } else { 0 };
        out.push(v)
    }
}
/// Units of a packet with lengths of `nal` bytes, or with start codes if that
/// is zero.
fn units(b: &[u8], nal: usize) -> impl Iterator<Item = &[u8]> {
    let mut codes = (nal == 0).then(|| crate::hevc::units(b));
    let mut rest = b;
    std::iter::from_fn(move || {
        if let Some(c) = &mut codes {
            return c.find(|u| !u.is_empty());
        }
        let n = number(rest.get(..nal)?) as usize;
        let unit = rest.get(nal..)?.get(..n).filter(|u| !u.is_empty())?;
        rest = &rest[nal + n..];
        Some(unit)
    })
}
fn open(path: &Path) -> Result<Input, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Input::new(Box::new(file)).ok_or_else(|| format!("{} cannot be read", path.display()))
}
/// What is needed to describe the packets of a movie.
struct Source {
    /// Boxes for all tracks.
    moov: Vec<u8>,
    parts: Vec<Part>,
    /// What `clips::lag` says about sound that is in step.
    bias: Option<f64>,
    /// Where the settings come from, for the result.
    origin: String,
}
/// The tracks of a healthy file and the box that describes them all.
fn learn(input: &mut Input) -> Result<Source, String> {
    const NO: &str = "The healthy file must be an MP4 or MOV file that plays";
    let (moov, tracks) = mp4::model(input).ok_or(NO)?;
    source(moov, tracks)
}
fn reference_bias(tracks: &[(Track, Vec<u8>)]) -> Option<f64> {
    let placed = |t: &Track| -> Vec<(u64, Packet)> {
        let list = t.packets.iter().take(4000);
        let mut list: Vec<_> = list.map(|p| (p.pos, *p)).collect();
        list.sort_by_key(|p| p.0);
        list
    };
    let video = tracks.iter().find(|t| t.0.codec.video());
    let audio = tracks.iter().find(|t| t.0.codec.audio());
    video.zip(audio).and_then(|(v, a)| {
        let (v, a) = (placed(&v.0), placed(&a.0));
        let first = v.iter().map(|p| p.1.time).fold(f64::MAX, f64::min);
        Some(clips::lag(&v, &a)?.0 - (a.first()?.1.time - first))
    })
}
fn source(moov: Vec<u8>, tracks: Vec<(Track, Vec<u8>)>) -> Result<Source, String> {
    let bias = reference_bias(&tracks);
    let mut parts = vec![];
    for (t, model) in tracks {
        parts.extend(parts::part(t, &model))
    }
    if !parts
        .iter()
        .any(|p| p.track.codec.video() || p.track.codec.audio() || p.distinct())
    {
        return Err("Files with these codecs cannot be repaired yet".into());
    }
    sort(&mut parts);
    Ok(Source {
        moov,
        parts,
        bias: bias.filter(|v| v.abs() < 5.),
        origin: String::new(),
    })
}
/// Pictures are the easiest to recognise, plain numbers the hardest.
fn sort(parts: &mut [Part]) {
    parts.sort_by_key(|p| match p.kind {
        Kind::Units(..) | Kind::ProRes | Kind::Jpeg | Kind::Telemetry => 0,
        Kind::Fixed(_) => 2,
        _ => 1,
    })
}
fn clock(seconds: f64) -> String {
    let n = seconds.round() as u64;
    format!("{}:{:02}", n / 60, n % 60)
}
/// What a new file contains, for the result.
#[derive(Default)]
struct Total {
    seconds: f64,
    parts: usize,
    /// Codec and size of the pictures, and the codec of the sound.
    video: Option<(String, [usize; 2])>,
    sound: Option<String>,
    /// Bytes of the damaged file that were of use.
    used: u64,
}
/// The work on one file.
struct Job<'a> {
    path: &'a Path,
    out: &'a Path,
    input: Input,
    map: Map,
    depth: depth::State,
    /// Takes a line about what is being done.
    report: &'a (dyn Fn(String) + Sync),
}
impl<'a> RepairOptions<'a> {
    /// Use automatic depth detection with cancellation and progress reporting.
    pub fn automatic(cancel: Arc<AtomicBool>, report: &'a (dyn Fn(String) + Sync)) -> Self {
        Self {
            depth: RepairDepth::Auto,
            cancel,
            report,
        }
    }
}

/// Write a playable copy and return the new path and summary.
/// Use [RepairOptions::automatic] for automatic depth detection.
pub fn repair(damaged: &Path, healthy: Option<&Path>, out: &Path, options: RepairOptions) -> Done {
    let result = repair_with_depth(damaged, healthy, out, options)?;
    Ok((result.path, result.text))
}

fn movie_total(parts: &[Part], list: &[clips::Clip]) -> Total {
    let video = parts.iter().map(|p| &p.track).find(|t| !t.codec.audio());
    let sound = parts.iter().map(|p| &p.track).find(|t| t.codec.audio());
    Total {
        seconds: list.iter().map(|c| c.length).sum(),
        parts: list.len(),
        video: video.map(|t| (t.codec.name().to_string(), t.size)),
        sound: sound.map(|t| t.codec.name().to_string()),
        used: list.iter().map(|c| c.place.end - c.place.start).sum(),
    }
}

impl Job<'_> {
    /// The kinds of data in the file, those that explain most first.
    fn shapes(&self) -> Vec<Shape> {
        let mut sums: Vec<(u64, Shape)> = vec![];
        for i in &self.map.islands {
            // Of streams only the start codes were counted.
            let covered = match i.shape {
                Shape::MpegStream => (i.covered << 10).min(i.range.end - i.range.start),
                s if s.stream() => (i.covered << 11).min(i.range.end - i.range.start),
                _ => i.covered,
            };
            match sums.iter_mut().find(|s| s.1 == i.shape) {
                Some(s) => s.0 += covered,
                None => sums.push((covered, i.shape)),
            }
        }
        sums.sort_by_key(|s| std::cmp::Reverse(s.0));
        sums.into_iter().map(|s| s.1).collect()
    }
    /// Where data of this kind is, with some room for the sound around it.
    fn ranges(&self, shape: Option<Shape>) -> Vec<Range<u64>> {
        const ROOM: u64 = 1 << 19;
        let mut out: Vec<Range<u64>> = vec![];
        let list = self.map.islands.iter().filter(|i| Some(i.shape) == shape);
        for i in list {
            let start = i.range.start.saturating_sub(ROOM);
            let end = (i.range.end + ROOM).min(self.map.len);
            match out.last_mut() {
                Some(r) if r.end >= start => r.end = r.end.max(end),
                _ => out.push(start..end),
            }
        }
        out
    }
    fn run(&mut self, healthy: Option<&Path>, model: Result<Option<Source>, String>) -> Done {
        let shapes = self.shapes();
        let first = shapes.first().copied();
        if let Some(s) = first.filter(|s| s.container()) {
            return self.other(s, healthy);
        }
        if healthy.is_some() && model.is_err() {
            let result = self.try_others(shapes, healthy);
            return if result.is_ok() || self.depth.stop() {
                result
            } else {
                model.and(result)
            };
        }
        if let Some(m) = model? {
            let has = |s: &Shape| match s {
                Shape::Avc => m.parts.iter().any(|p| p.track.codec == Codec::Avc),
                Shape::Hevc => m.parts.iter().any(|p| p.track.codec == Codec::Hevc),
                Shape::ProRes => m.parts.iter().any(|p| matches!(p.kind, Kind::ProRes)),
                Shape::Jpeg => m.parts.iter().any(|p| matches!(p.kind, Kind::Jpeg)),
                _ => false,
            };
            let shape = shapes.into_iter().find(has);
            return self.movie(shape, Some(m));
        }
        self.try_shapes(shapes)
    }

    fn try_others(&mut self, shapes: Vec<Shape>, good: Option<&Path>) -> Done {
        // What looks like one kind of data may be another by chance.
        let mut result = Err(NOTHING.into());
        for s in shapes.into_iter().filter(|s| !s.boxed()).take(3) {
            index::active().ok_or(STOP)?;
            self.depth.reset();
            result = self.other(s, good);
            if result.is_ok() || self.depth.stop() {
                break;
            }
        }
        result
    }

    fn try_shapes(&mut self, shapes: Vec<Shape>) -> Done {
        let mut result = Err(NOTHING.into());
        // Try sound alone last, even if no shape was recognized.
        let list = shapes.into_iter().take(3).map(Some).chain([None]);
        for shape in list {
            index::active().ok_or(STOP)?;
            self.depth.reset();
            result = match shape {
                Some(s) if !s.boxed() => self.other(s, None),
                _ => self.movie(shape, None),
            };
            if result.is_ok() || self.depth.stop() {
                break;
            }
        }
        result
    }
    /// Collect what is left of a file that is no movie with an index.
    fn other(&mut self, shape: Shape, healthy: Option<&Path>) -> Done {
        match shape {
            Shape::Aac | Shape::Mpa | Shape::Dolby | Shape::Ogg => self.bare(shape),
            _ => self.wrapped(shape, healthy),
        }
    }
    fn movie_ranges(&self, shape: Option<Shape>, start: u64, end: u64) -> Vec<Range<u64>> {
        let mut ranges = self.ranges(shape);
        if ranges.is_empty() {
            ranges.push(start..end)
        }
        // The index at the end or the start is no media data. There may be
        // more than one box of it, though.
        let list = self.map.islands.iter().filter(|i| Some(i.shape) == shape);
        let pieces = list.flat_map(|i| &i.pieces);
        let edges = pieces.fold((u64::MAX, 0), |(a, b), p| (a.min(p.start), b.max(p.start)));
        if let Some(r) = ranges.first_mut()
            && start > r.start
            && start < r.end
            && start <= edges.0
        {
            r.start = start
        }
        if let Some(r) = ranges.last_mut()
            && end > r.start
            && end < r.end
            && end > edges.1
        {
            r.end = end
        }
        ranges
    }
    fn movie_samples(&mut self, shape: Option<Shape>, codec: Option<&Codec>) -> Vec<Sample> {
        let mut samples = vec![];
        if let Some(c) = codec {
            let list = self.map.islands.iter().filter(|i| Some(i.shape) == shape);
            let mut list: Vec<_> = list.collect();
            list.sort_by_key(|i| std::cmp::Reverse(i.covered));
            for i in list.into_iter().take(3) {
                samples.extend(Sample::read(&mut self.input, c, &i.pieces))
            }
        }
        samples
    }
    /// Rebuild an MP4 or MOV file from the units and samples found.
    fn movie(&mut self, shape: Option<Shape>, model: Option<Source>) -> Done {
        let codec = match shape {
            Some(Shape::Avc) => Some(Codec::Avc),
            Some(Shape::Hevc) => Some(Codec::Hevc),
            _ => None,
        };
        let (start, end) = mp4::media(&mut self.input);
        let ranges = self.movie_ranges(shape, start, end);
        let samples = self.movie_samples(shape, codec.as_ref());
        index::active().ok_or(STOP)?;
        let source = match model {
            Some(s) => {
                if let Some(c) = &codec {
                    let part = s.parts.iter().find(|p| p.track.codec == *c);
                    let fits = |s: &Sample| part.is_some_and(|p| s.fits(&p.track));
                    if !samples.iter().any(fits) {
                        return Err("The healthy file was made with other settings \
                                    than the damaged one"
                            .into());
                    }
                }
                s
            }
            None => self.settings(codec.as_ref(), &samples, &ranges)?,
        };
        self.finish(source, &ranges, start)
    }
    /// Collect the packets and write the new file.
    fn finish(&mut self, source: Source, ranges: &[Range<u64>], start: u64) -> Done {
        let mut parts = source.parts;
        (self.report)("Collecting pictures and sound…".into());
        let units = self.map.islands.iter().filter(|i| i.shape.boxed());
        let mut known: Vec<u64> = units.flat_map(|i| &i.pieces).map(|p| p.start).collect();
        known.sort_unstable();
        let found = parts::collect(&mut self.input, &mut parts, ranges, known).ok_or(STOP)?;
        parts.retain_mut(|p| p.finish().is_some());
        parts.retain(|p| p.track.size[0] > 0 || p.track.codec.audio());
        let mut runs = clips::select(&mut self.input, &parts, &found, start).ok_or(STOP)?;
        let guessed = guess::settle(&mut parts, &mut runs);
        let list = clips::arrange(&mut parts, &runs, start, source.bias);
        let list = list.ok_or_else(|| {
            if index::active().is_some() {
                NOTHING
            } else {
                STOP
            }
        })?;
        parts.retain(|p| !p.track.packets.is_empty());
        if list.is_empty() || parts.is_empty() {
            return Err(NOTHING.into());
        }
        let out = self.target(near::MOVIES, "mp4")?;
        self.save_movie(&source.moov, &mut parts, &out)?;
        let total = movie_total(&parts, &list);
        let mut text = self.describe(&total, &source.origin);
        if let Some(fps) = guessed {
            text += &format!(". Its speed is assumed to be {fps} pictures per second")
        }
        Ok((out, text))
    }
    /// The place of the new file. Its name must end in one of `kinds`.
    fn target(&mut self, kinds: &[&str], usual: &str) -> Destination {
        let end = self.out.extension().unwrap_or_default().to_string_lossy();
        if kinds.iter().any(|k| end.eq_ignore_ascii_case(k)) {
            return Ok(self.out.to_path_buf());
        }
        let out = self.out.with_extension(usual);
        if out.exists() {
            self.depth.terminal = true;
            return Err(format!("{} exists already", out.display()));
        }
        Ok(out)
    }
    /// A file that disappears again if the repair fails.
    fn fresh(&self) -> Result<tempfile::NamedTempFile, String> {
        let folder = self.out.parent().filter(|p| !p.as_os_str().is_empty());
        tempfile::NamedTempFile::new_in(folder.unwrap_or(Path::new("."))).map_err(|e| e.to_string())
    }
    /// The result in one line.
    fn describe(&mut self, t: &Total, origin: &str) -> String {
        let mut text = t.summary();
        if !origin.is_empty() {
            text += &format!(", {origin}")
        }
        self.depth.origin = origin.to_owned();
        let used = t.used.saturating_add(self.map.blank);
        let lost = self.map.len.saturating_sub(used);
        self.depth.discarded_bytes = lost;
        if lost * 50 > self.map.len {
            text += &format!(
                ". {}% of the file was unusable",
                (lost * 100).div_ceil(self.map.len.max(1)).min(99)
            )
        }
        text
    }
}
impl Total {
    fn summary(&self) -> String {
        let mut text = format!("Repaired {}", clock(self.seconds));
        if self.parts > 1 {
            text += &format!(" in {} parts", self.parts)
        }
        match (&self.video, &self.sound) {
            (Some((codec, [w, h])), sound) => {
                // Codecs have two names.
                let short = |s: &str| s.split(" / ").next().unwrap_or(s).to_string();
                text += &format!(", {} {w} × {h}", short(codec));
                match sound {
                    Some(s) => text += &format!(" with {}", short(s)),
                    None => text += " without sound",
                }
            }
            (None, Some(s)) => text += &format!(" of sound, {s}, no pictures"),
            _ => (),
        }
        text
    }
}
#[cfg(test)]
mod tests;
