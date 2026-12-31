//! Local file playback. The child owns the parser and codec state. It can
//! only reply to a request with bounded presentation data. The parent owns
//! all paths, URLs, SDL devices and the queue. Never retry a failed child
//! with an in-process decoder.
use super::*;
mod photo;

mod frames;
mod worker;
use crate::isolation::{OPEN, STEP, Session};
#[cfg(test)]
use frames::read_news;
use frames::{Inspector, part, read_picture, read_timeline, send_part, write_times};
use photo::Layout;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io::{self, Read, Write},
    path::Path,
    sync::mpsc::TrySendError,
};
use worker::serve_inner;
type ResultIo<T> = io::Result<T>;
const MAX_HEADER: usize = 12 << 20;
const MAX_INFO: usize = 1 << 16;
const MAX_PIXELS: usize = 8192 * 8192;
/// Three planes with two bytes each, and what tells them apart from RGB.
const MAX_PICTURE: usize = largest(MAX_PIXELS);
const fn largest(pixels: usize) -> usize {
    pixels * 6 + 64
}
const MAX_PICTURES: usize = 4_000_000;
/// How often the parent asks whether all of the file has been read.
const ASK: Duration = Duration::from_millis(250);

// A menu decision supersedes a legacy compatibility launch. Nothing
// here can grant access to other decoder jobs or change a future launch.
static RESTRICT: AtomicBool = AtomicBool::new(false);

pub(crate) fn restrict() {
    RESTRICT.store(true, Ordering::Release);
}

pub(crate) fn local_file(path: &Path) -> bool {
    let name = path.to_string_lossy();
    !name.contains("://")
        && !name.starts_with("//")
        && !name.starts_with(r"\\")
        && !bear_player::network::remote(path)
}

pub(crate) fn required(hardware: bool) -> bool {
    crate::antivirus::enabled() || (!hardware && enabled())
}

pub(crate) fn enabled() -> bool {
    // A Rust unit-test harness has no application main. Integration runs
    // supply the real binary. Installed binaries ignore that test variable.
    #[cfg(test)]
    if std::env::var_os("BEAR_TEST_WORKER").is_none() {
        return false;
    }
    crate::antivirus::enabled()
        || RESTRICT.load(Ordering::Acquire)
        || !std::env::args_os().any(|s| s == "--compatibility")
}
fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid decoder response")
}
fn write_bytes(out: &mut dyn Write, b: &[u8], max: usize) -> ResultIo<()> {
    if b.len() > max {
        return Err(bad());
    }
    out.write_all(&(b.len() as u32).to_le_bytes())?;
    out.write_all(b)
}
fn bytes(src: &mut dyn Read, max: usize) -> ResultIo<Vec<u8>> {
    let mut n = [0; 4];
    src.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    if n > max {
        return Err(bad());
    }
    let mut b = Vec::new();
    b.try_reserve_exact(n).map_err(|_| bad())?;
    // Pictures are large, so the memory is not cleared before.
    if src.take(n as u64).read_to_end(&mut b)? < n {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(b)
}
fn write_json(out: &mut dyn Write, x: &impl Serialize, max: usize) -> ResultIo<()> {
    write_bytes(out, &serde_json::to_vec(x)?, max)
}
fn read_json<T: DeserializeOwned>(src: &mut dyn Read, max: usize) -> ResultIo<T> {
    serde_json::from_slice(&bytes(src, max)?).map_err(|_| bad())
}
#[derive(Serialize, Deserialize)]
enum Start {
    Cover,
    Media {
        // A display name and extension only. The worker always reads fd 3 or
        // the single inherited Windows handle, never a path from this message.
        name: String,
        slide: f64,
        choice: photo::Choice,
        // Whether to read the rest of a film that starts by a part.
        rest: bool,
    },
}
#[derive(Serialize, Deserialize)]
struct Opened {
    details: Details,
    // More becomes known after the start.
    soon: bool,
    description: Result<Description, String>,
    end: f64,
    replay: f32,
    art: Option<(usize, usize)>,
}
#[derive(Default, Serialize, Deserialize)]
struct Pull {
    seek: Option<(f64, i64)>,
    /// Asks for an `Answer` in place of a part.
    ask: bool,
    /// The colours that the parent's graphics card converts.
    card: Card,
}
#[derive(Serialize, Deserialize)]
enum Answer {
    Wait,
    /// Nothing if the rest of the file could not be read.
    Done(Option<Box<Facts>>),
}
/// Comes before a timeline and, if there are new ones, the captions.
#[derive(Serialize, Deserialize)]
struct News {
    fps: f64,
    end: f64,
    moved: isize,
    captions: bool,
}
#[derive(Serialize, Deserialize)]
struct Part {
    recovered: u64,
    last: bool,
    micros: u64,
    news: Option<News>,
    image: Option<ImageHeader>,
}
type ImageHeader = (usize, Option<usize>, Option<Inspector>);
const FPS: std::ops::RangeInclusive<f64> = 0.000001..=1_000_000.;
const LENGTH: std::ops::RangeInclusive<f64> = 0.0..=u32::MAX as f64;
const MAX_CAPTIONS: usize = 1024;
fn too_many(tracks: usize, captions: usize, chapters: usize, missing: usize) -> bool {
    tracks > 65536 || captions > MAX_CAPTIONS || chapters > 100_000 || missing > 1_000_000
}
fn valid_size(w: usize, h: usize) -> bool {
    (1..=8192).contains(&w) && (1..=8192).contains(&h)
}

fn valid_layout(m: &Description) -> bool {
    (!m.video || valid_size(m.w, m.h))
        && m.w <= 8192
        && m.h <= 8192
        && (1..=1_536_000).contains(&m.rate)
        && FPS.contains(&m.fps)
        && LENGTH.contains(&m.duration)
        && (0.0..=10000.).contains(&m.pixel)
        && m.turns <= 3
}
fn validate(m: &Description) -> ResultIo<()> {
    if m.live
        || !m.audio && !m.video
        || !valid_layout(m)
        || too_many(
            m.tracks,
            m.captions.len(),
            m.chapters.len(),
            m.missing.len(),
        )
    {
        return Err(bad());
    }
    Ok(())
}

/// Leaves out a timeline that the parent has already.
#[derive(Default)]
struct Told(Option<(usize, u64, u64, u64)>);
impl Told {
    fn check(&mut self, chunk: &mut Chunk) {
        let Some(k) = &chunk.known else { return };
        let (starts, end) = k.timeline.display_times();
        let first = starts.first().map_or(0, |t| t.to_bits());
        let now = Some((starts.len(), first, end.to_bits(), k.fps.to_bits()));
        if self.0 == now && k.moved == 0 && k.captions.is_none() {
            chunk.known = None
        }
        self.0 = now
    }
}

pub(crate) fn serve(
    file: fs::File,
    mut input: impl Read,
    mut out: impl Write,
) -> Result<(), String> {
    serve_inner(file, &mut input, &mut out).map_err(|e| e.to_string())
}

mod parent;
pub(super) use parent::load;
fn read_art(input: &mut dyn Read, (w, h): (usize, usize)) -> ResultIo<Art> {
    if !valid_size(w, h) {
        return Err(bad());
    }
    let data = bytes(input, w * h * 3)?;
    if data.len() != w * h * 3 {
        return Err(bad());
    }
    Ok(Art { w, h, data })
}
// A sibling image receives its own file handle and isolated decoder.
// It is optional, so a missing or unreadable cover never stops the music.
fn sibling_cover(job: &Request) -> Option<Art> {
    cover_files(&job.path).find_map(|path| {
        let file = crate::antivirus::checked_file(&path, &job.cancel).ok()?;
        let mut session = Session::start(&file).ok()?;
        session
            .request(STEP, &job.cancel, |w, r| {
                write_json(w, &Start::Cover, 4096)?;
                w.flush()?;
                let size: Option<(usize, usize)> = read_json(r, 128)?;
                size.map(|size| read_art(r, size)).transpose()
            })
            .ok()
            .flatten()
    })
}
fn is_dvd(path: &Path) -> bool {
    // Disc titles span multiple VOBs. Live transports own sockets and
    // cannot be represented by a single read-only file.
    extension(path) == "ifo"
        || (extension(path) == "dvd"
            && path
                .parent()
                .is_some_and(|p| extension(p) == "ifo" && p.is_file()))
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../tests/fixtures/mod.rs"]
mod fixtures;
#[cfg(all(test, target_os = "linux"))]
mod part_tests;
#[cfg(all(test, target_os = "linux"))]
mod process_tests;
#[cfg(all(test, target_os = "linux"))]
mod speed_tests;
#[cfg(test)]
mod tests;
