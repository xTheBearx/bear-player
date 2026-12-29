// Give a movie file whose index was never written a new one, and collect what
// is left of a file that was damaged in other ways. The complete file is
// searched for stretches of media data. Their settings come from the file
// itself, from a healthy file of the same camera or program, or from trying
// what fits. The damaged file is only read.
mod avc;
mod boxes;
mod clips;
mod guess;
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
fn source(moov: Vec<u8>, tracks: Vec<(Track, Vec<u8>)>) -> Result<Source, String> {
    let placed = |t: &Track| -> Vec<(u64, Packet)> {
        let list = t.packets.iter().take(4000);
        let mut list: Vec<_> = list.map(|p| (p.pos, *p)).collect();
        list.sort_by_key(|p| p.0);
        list
    };
    let video = tracks.iter().find(|t| t.0.codec.video());
    let audio = tracks.iter().find(|t| t.0.codec.audio());
    let bias = video.zip(audio).and_then(|(v, a)| {
        let (v, a) = (placed(&v.0), placed(&a.0));
        let first = v.iter().map(|p| p.1.time).fold(f64::MAX, f64::min);
        Some(clips::lag(&v, &a)?.0 - (a.first()?.1.time - first))
    });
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
    /// Takes a line about what is being done.
    report: &'a (dyn Fn(String) + Sync),
}
/// Write a playable copy of what is left of `damaged` and describe the
/// result. Without a healthy file the settings are searched for. The copy is
/// `out`, with another extension if the kind of file does not match it.
/// `report` hears about the progress.
pub fn repair(
    damaged: &Path,
    healthy: Option<&Path>,
    out: &Path,
    cancel: Arc<AtomicBool>,
    report: &(dyn Fn(String) + Sync),
) -> Done {
    if out.exists() {
        return Err(format!("{} exists already", out.display()));
    }
    index::interruptible(cancel, || {
        let input = open(damaged)?;
        // Files of other kinds have their settings elsewhere.
        let model = healthy.map(|p| learn(&mut open(p)?)).transpose();
        let told = std::sync::atomic::AtomicU64::new(u64::MAX);
        let map = scan::scan(damaged, &|done, all| {
            let part = done * 100 / all.max(1);
            if told.swap(part, std::sync::atomic::Ordering::Relaxed) != part {
                report(format!("Searching the file… {part}%"))
            }
        });
        let mut job = Job {
            path: damaged,
            out,
            input,
            map: map.ok_or(STOP)?,
            report,
        };
        let result = job.run(healthy, model);
        index::active().ok_or(STOP)?;
        result
    })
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
            // What looks like one kind of data may be another by chance.
            let mut result = Err(NOTHING.into());
            for s in shapes.into_iter().filter(|s| !s.boxed()).take(3) {
                result = self.other(s, healthy);
                if result.is_ok() || index::active().is_none() {
                    break;
                }
            }
            return if result.is_ok() {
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
        let mut result = Err(NOTHING.into());
        // What looks like one kind of data may be another by chance.
        let mut list: Vec<_> = shapes.into_iter().take(3).map(Some).collect();
        // Sound alone may leave no trace that is sure.
        list.push(None);
        for shape in list {
            result = match shape {
                Some(s) if !s.boxed() => self.other(s, None),
                _ => self.movie(shape, None),
            };
            if result.is_ok() || index::active().is_none() {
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
    /// Rebuild an MP4 or MOV file from the units and samples found.
    fn movie(&mut self, shape: Option<Shape>, model: Option<Source>) -> Done {
        let codec = match shape {
            Some(Shape::Avc) => Some(Codec::Avc),
            Some(Shape::Hevc) => Some(Codec::Hevc),
            _ => None,
        };
        let (start, end) = mp4::media(&mut self.input);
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
        let mut samples = vec![];
        if let Some(c) = &codec {
            let list = self.map.islands.iter().filter(|i| Some(i.shape) == shape);
            let mut list: Vec<_> = list.collect();
            list.sort_by_key(|i| std::cmp::Reverse(i.covered));
            for i in list.into_iter().take(3) {
                samples.extend(Sample::read(&mut self.input, c, &i.pieces))
            }
        }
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
    /// Find settings that fit.
    fn settings(
        &mut self,
        codec: Option<&Codec>,
        samples: &[Sample],
        ranges: &[Range<u64>],
    ) -> Result<Source, String> {
        (self.report)("Looking for settings that fit…".into());
        if let Some(s) = self.index(codec, samples) {
            return Ok(s);
        }
        let sound = guess::sound(&mut self.input, codec, samples, ranges);
        index::active().ok_or(STOP)?;
        let mut backup = None;
        // Settings inside the file fit best, then those of other recordings.
        let own = codec.and_then(|c| guess::own(c, samples, &self.map));
        if own.is_none() {
            for path in near::list(self.path, near::MOVIES) {
                index::active().ok_or(STOP)?;
                let source = open(&path).and_then(|mut i| learn(&mut i));
                let Ok(mut s) = source else { continue };
                let video = s.parts.iter().find(|p| !p.track.codec.audio());
                let fits = match (codec, video) {
                    (Some(c), Some(p)) => {
                        p.track.codec == *c && samples.iter().any(|s| s.fits(&p.track))
                    }
                    (None, None) => sound.is_some(),
                    _ => false,
                };
                if !fits {
                    continue;
                }
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                s.origin = format!("using the settings of {name}");
                let own = s.parts.iter().find(|p| p.track.codec.audio());
                if guess::alike(own, sound.as_ref()) {
                    return Ok(s);
                }
                backup.get_or_insert(s);
            }
        }
        // The pictures of another recording, with sound of its own.
        if let Some(mut s) = backup {
            s.parts.retain(|p| !p.track.codec.audio());
            s.parts.extend(sound.map(|v| v.part()));
            return Ok(s);
        }
        let found = match (codec, own) {
            (None, _) => None,
            (_, Some(v)) => Some(v),
            (Some(c), None) => {
                Some(guess::video(c, samples, &self.map.notes, self.report).ok_or(NOTHING)?)
            }
        };
        index::active().ok_or(STOP)?;
        guess::source(&mut self.input, found, sound, &self.map).ok_or(NOTHING.into())
    }
    /// An index that survived somewhere in the file.
    fn index(&mut self, codec: Option<&Codec>, samples: &[Sample]) -> Option<Source> {
        for &pos in &self.map.indexes {
            let n = be(self.input.get(pos, 4)?, 0)? as u64;
            let Some(data) = self.input.get(pos, n as usize) else {
                continue;
            };
            let mut alone = Input::new(Box::new(std::io::Cursor::new(data.to_vec())))?;
            let Ok(mut s) = learn(&mut alone) else {
                continue;
            };
            let part = s.parts.iter().find(|p| Some(&p.track.codec) == codec);
            let fits = |s: &Sample| part.is_some_and(|p| s.fits(&p.track));
            if codec.is_none() || samples.iter().any(fits) {
                s.origin = "using the index in the file".into();
                return Some(s);
            }
        }
        None
    }
    /// Collect the packets and write the new file.
    fn finish(&mut self, source: Source, ranges: &[Range<u64>], start: u64) -> Done {
        let Source {
            moov,
            mut parts,
            bias,
            origin,
        } = source;
        (self.report)("Collecting pictures and sound…".into());
        let units = self.map.islands.iter().filter(|i| i.shape.boxed());
        let mut known: Vec<u64> = units.flat_map(|i| &i.pieces).map(|p| p.start).collect();
        known.sort_unstable();
        let found = parts::collect(&mut self.input, &mut parts, ranges, known).ok_or(STOP)?;
        parts.retain_mut(|p| p.finish().is_some());
        parts.retain(|p| p.track.size[0] > 0 || p.track.codec.audio());
        let mut runs = clips::select(&mut self.input, &parts, &found, start).ok_or(STOP)?;
        let guessed = guess::settle(&mut parts, &mut runs);
        let list = clips::arrange(&mut parts, &runs, start, bias);
        let list = list.ok_or(STOP)?;
        parts.retain(|p| !p.track.packets.is_empty());
        if list.is_empty() || parts.is_empty() {
            return Err(NOTHING.into());
        }
        let out = self.target(near::MOVIES, "mp4")?;
        let file = self.fresh()?;
        write(&mut self.input, &moov, &parts, file.as_file(), self.report)?;
        index::active().ok_or(STOP)?;
        file.persist_noclobber(&out).map_err(|e| e.to_string())?;
        let video = parts.iter().map(|p| &p.track).find(|t| !t.codec.audio());
        let sound = parts.iter().map(|p| &p.track).find(|t| t.codec.audio());
        let total = Total {
            seconds: list.iter().map(|c| c.length).sum(),
            parts: list.len(),
            video: video.map(|t| (t.codec.name().to_string(), t.size)),
            sound: sound.map(|t| t.codec.name().to_string()),
            used: list.iter().map(|c| c.place.end - c.place.start).sum(),
        };
        let mut text = self.describe(&total, &origin);
        if let Some(fps) = guessed {
            text += &format!(". Its speed is assumed to be {fps} pictures per second")
        }
        Ok((out, text))
    }
    /// The place of the new file. Its name must end in one of `kinds`.
    fn target(&self, kinds: &[&str], usual: &str) -> Result<PathBuf, String> {
        let end = self.out.extension().unwrap_or_default().to_string_lossy();
        if kinds.iter().any(|k| end.eq_ignore_ascii_case(k)) {
            return Ok(self.out.to_path_buf());
        }
        let out = self.out.with_extension(usual);
        if out.exists() {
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
    fn describe(&self, t: &Total, origin: &str) -> String {
        let mut text = format!("Repaired {}", clock(t.seconds));
        if t.parts > 1 {
            text += &format!(" in {} parts", t.parts)
        }
        match (&t.video, &t.sound) {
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
        if !origin.is_empty() {
            text += &format!(", {origin}")
        }
        // Zeros at the end are no loss.
        let lost = self.map.len.saturating_sub(t.used + self.map.blank);
        if lost * 50 > self.map.len {
            text += &format!(
                ". {}% of the file was unusable",
                (lost * 100).div_ceil(self.map.len.max(1)).min(99)
            )
        }
        text
    }
}
fn write(
    input: &mut Input,
    moov: &[u8],
    parts: &[Part],
    file: &File,
    report: &(dyn Fn(String) + Sync),
) -> Result<(), String> {
    let fail = |e: std::io::Error| e.to_string();
    let mut file = BufWriter::with_capacity(1 << 20, file);
    let brand = boxes::boxed(b"ftyp", &[b"isom\0\0\x02\0isomiso2mp41"]);
    file.write_all(&brand).map_err(fail)?;
    let mut order: Vec<(f64, usize, usize)> = vec![];
    for (i, p) in parts.iter().enumerate() {
        let mut times: Vec<f64> = p.track.packets.iter().map(|p| p.time).collect();
        times.sort_by(f64::total_cmp);
        order.extend(times.into_iter().enumerate().map(|(k, t)| (t, i, k)))
    }
    // Half a second of each track at a time keeps reading sequential.
    order.sort_by_key(|&(t, i, k)| ((t * 2.) as u64, i, k));
    let size: u64 = parts.iter().map(|p| p.track.bytes()).sum();
    file.write_all(&[0, 0, 0, 1, b'm', b'd', b'a', b't'])
        .map_err(fail)?;
    file.write_all(&(16 + size).to_be_bytes()).map_err(fail)?;
    let mut pos = brand.len() as u64 + 16;
    let mut places = vec![vec![]; parts.len()];
    let count = order.len().max(1);
    for (done, (_, i, k)) in order.into_iter().enumerate() {
        if done % 1024 == 0 {
            report(format!("Writing the new file… {}%", done * 100 / count))
        }
        let packet = &parts[i].track.packets[k];
        let data = if packet.pos == clips::SILENCE {
            vec![0; packet.size as usize]
        } else {
            let data = parts[i].track.data(input, packet);
            data.ok_or("The damaged file cannot be read")?
        };
        file.write_all(&data).map_err(fail)?;
        places[i].push((pos, packet.size));
        pos += packet.size as u64;
        index::active().ok_or(STOP)?
    }
    let bad = "The healthy file has an unusual index";
    let head = atom(moov, b"mvhd").ok_or(bad)?;
    let scale = be(head, if head.first() == Some(&1) { 20 } else { 12 }).ok_or(bad)? as u64;
    let length = parts.iter().map(Part::seconds).fold(0., f64::max);
    let mut body = boxes::boxed(
        b"mvhd",
        &[&boxes::header(head, 4, (length * scale as f64) as u64).ok_or(bad)?],
    );
    for (p, places) in parts.iter().zip(&places) {
        body.extend(boxes::describe(p, places, scale).ok_or(bad)?)
    }
    file.write_all(&boxes::boxed(b"moov", &[&body]))
        .map_err(fail)?;
    file.flush().map_err(fail)
}
#[test]
fn sound_gets_a_new_index() {
    use crate::Media;
    let file = crate::codec_tests::fixture(include_str!("../tests/fixtures/ps.m4a.b64"));
    let folder = tempfile::tempdir().unwrap();
    let [healthy, damaged, out] =
        ["healthy.m4a", "damaged.m4a", "out.m4a"].map(|n| folder.path().join(n));
    std::fs::write(&healthy, &file).unwrap();
    // Only the media data is left, without its size.
    let place = file.windows(4).position(|w| w == b"mdat").unwrap() - 4;
    let size = number(&file[place..place + 4]) as usize;
    let mut data = file[place..place + size].to_vec();
    data[..4].fill(0);
    std::fs::write(&damaged, &data).unwrap();
    assert!(Media::playback(&damaged).is_err());
    let text = repair(&damaged, Some(&healthy), &out, Default::default(), &|_| ())
        .unwrap()
        .1;
    assert!(text.starts_with("Repaired 0:0"), "{text}");
    assert!(repair(&damaged, Some(&healthy), &out, Default::default(), &|_| ()).is_err());
    let load = |p: &Path| {
        let mut input = open(p).unwrap();
        let t = mp4::model(&mut input).unwrap().1.remove(0).0;
        let list = t.packets.iter();
        list.map(|p| t.data(&mut input, p).unwrap())
            .collect::<Vec<_>>()
    };
    let (old, new) = (load(&healthy), load(&out));
    assert!(!old.is_empty() && old == new, "{} {}", old.len(), new.len());
}
/// Bytes without a pattern.
#[cfg(test)]
fn noise(n: usize) -> Vec<u8> {
    let mut v = 0x2545_f491_4f6c_dd1du64;
    let next = |_| {
        v ^= v << 13;
        v ^= v >> 7;
        v ^= v << 17;
        (v >> 24) as u8
    };
    (0..n).map(next).collect()
}
#[test]
fn pictures_are_found_behind_damage() {
    let files = [
        (
            Codec::Avc,
            include_str!("../tests/fixtures/lost-h264.mp4.b64"),
        ),
        (
            Codec::Hevc,
            include_str!("../tests/fixtures/lost-hevc.mp4.b64"),
        ),
    ];
    for (codec, text) in files {
        let file = crate::codec_tests::fixture(text);
        let folder = tempfile::tempdir().unwrap();
        let [damaged, out] = ["damaged.bin", "out.mp4"].map(|n| folder.path().join(n));
        let place = file.windows(4).position(|w| w == b"mdat").unwrap() - 4;
        let size = number(&file[place..place + 4]) as usize;
        // Noise, zeros and then the pictures without their settings.
        let mut data = noise(300_000);
        data.extend(vec![0; 200_000]);
        data.extend(&file[place + 8..place + size]);
        data.extend(noise(50_000));
        std::fs::write(&damaged, &data).unwrap();
        let (_, text) = repair(&damaged, None, &out, Default::default(), &|_| ()).unwrap();
        assert!(
            text.contains("320 × 180 without sound, with guessed"),
            "{text}"
        );
        let mut input = open(&out).unwrap();
        let t = mp4::model(&mut input).unwrap().1.remove(0).0;
        assert_eq!((t.codec, t.packets.len()), (codec, 15));
        // Nothing is written if the repair is cancelled.
        let stop = Arc::new(AtomicBool::new(true));
        let other = folder.path().join("other.mp4");
        assert!(repair(&damaged, None, &other, stop, &|_| ()).is_err());
        assert!(!other.exists());
    }
}
#[test]
fn noise_is_not_repaired() {
    let folder = tempfile::tempdir().unwrap();
    let [damaged, out] = ["damaged.mp4", "out.mp4"].map(|n| folder.path().join(n));
    std::fs::write(&damaged, noise(2_000_000)).unwrap();
    assert!(repair(&damaged, None, &out, Default::default(), &|_| ()).is_err());
    assert!(!out.exists() && !out.with_extension("mkv").exists());
}
