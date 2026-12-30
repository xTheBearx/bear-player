//! Local file playback. The child owns the parser and codec state. It can
//! only reply to a request with bounded presentation data. The parent owns
//! all paths, URLs, SDL devices and the queue. Never retry a failed child
//! with an in-process decoder.
use super::*;
use crate::isolation::{OPEN, STEP, Session};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io::{self, Read, Write},
    path::Path,
    sync::mpsc::TrySendError,
};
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

pub(crate) fn enabled() -> bool {
    // A Rust unit-test harness has no application main. Integration runs
    // supply the real binary. Installed binaries ignore that test variable.
    #[cfg(test)]
    if std::env::var_os("BEAR_TEST_WORKER").is_none() {
        return false;
    }
    crate::antivirus::enabled() || !std::env::args_os().any(|s| s == "--compatibility")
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
        track: usize,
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
    image: Option<(usize, Option<usize>, Option<Inspector>)>,
}
#[derive(Serialize, Deserialize)]
struct Inspector {
    kind: String,
    bytes: usize,
    depth: usize,
    cols: usize,
    crop: [usize; 2],
    count: usize,
}
impl Inspector {
    fn describe(i: &bear_player::FrameInfo) -> Self {
        Self {
            kind: i.kind.to_owned(),
            bytes: i.bytes,
            depth: i.depth,
            cols: i.cols,
            crop: i.crop,
            count: i.blocks.len(),
        }
    }
    fn read(self, src: &mut dyn Read) -> ResultIo<Arc<bear_player::FrameInfo>> {
        if !(1..=1024).contains(&self.cols)
            || self.count > self.cols * 1024
            || self.depth > 16
            || self.crop.iter().any(|n| *n > 16384)
        {
            return Err(bad());
        }
        let kind = match self.kind.as_str() {
            "IDR" => "IDR",
            "B" => "B",
            "P" => "P",
            "I" => "I",
            _ => return Err(bad()),
        };
        let mut blocks = Vec::with_capacity(self.count);
        let raw = bytes(src, self.count * 20)?;
        if raw.len() != self.count * 20 {
            return Err(bad());
        }
        for row in raw.as_chunks::<20>().0 {
            let qp = i16::from_le_bytes([row[0], row[1]]);
            let motion = std::array::from_fn(|i| {
                if row[3] & (1 << i) == 0 {
                    return None;
                }
                Some(std::array::from_fn(|j| {
                    let begin = 4 + 8 * i + 4 * j;
                    i32::from_le_bytes(row[begin..begin + 4].try_into().unwrap())
                        .clamp(-1_000_000, 1_000_000)
                }))
            });
            blocks.push(bear_player::BlockInfo {
                qp,
                large: row[2] != 0,
                motion,
            });
        }
        Ok(Arc::new(bear_player::FrameInfo {
            kind,
            bytes: self.bytes,
            depth: self.depth,
            cols: self.cols,
            crop: self.crop,
            blocks,
        }))
    }
}
fn write_times(out: &mut dyn Write, starts: &[f64]) -> ResultIo<()> {
    let times: Vec<u8> = starts.iter().flat_map(|t| t.to_le_bytes()).collect();
    write_bytes(out, &times, 8 * MAX_PICTURES)
}
fn read_timeline(src: &mut dyn Read, end: f64) -> ResultIo<bear_player::Timeline> {
    let times = bytes(src, 8 * MAX_PICTURES)?;
    if times.len() % 8 != 0 {
        return Err(bad());
    }
    let starts = times
        .as_chunks::<8>()
        .0
        .iter()
        .copied()
        .map(f64::from_le_bytes);
    bear_player::Timeline::from_display_times(starts.collect(), end).ok_or_else(bad)
}
fn read_news(news: News, src: &mut dyn Read) -> ResultIo<Known> {
    if !FPS.contains(&news.fps) || news.moved.unsigned_abs() > MAX_PICTURES {
        return Err(bad());
    }
    let timeline = read_timeline(src, news.end)?;
    let captions = if news.captions {
        let captions: Vec<Vec<Cue>> = read_json(src, MAX_HEADER)?;
        if captions.len() > MAX_CAPTIONS {
            return Err(bad());
        }
        Some(captions)
    } else {
        None
    };
    Ok(Known {
        timeline,
        fps: news.fps,
        moved: news.moved,
        captions,
    })
}
fn send_part(out: &mut dyn Write, mut chunk: Chunk) -> ResultIo<()> {
    let image = chunk.image.as_ref().map(|im| {
        (
            im.index,
            im.field,
            im.info.as_deref().map(Inspector::describe),
        )
    });
    if let Some(known) = &mut chunk.known {
        // They come with everything else once the file has been read.
        let size = |c: &Vec<_>| serde_json::to_vec(c).map_or(usize::MAX, |b| b.len());
        known.captions.take_if(|c| size(c) > MAX_HEADER);
    }
    let part = Part {
        news: chunk.known.as_ref().map(|k| News {
            fps: k.fps,
            end: k.timeline.display_times().1,
            moved: k.moved,
            captions: k.captions.is_some(),
        }),
        recovered: chunk.recovered,
        last: chunk.last,
        micros: chunk.elapsed.as_micros() as u64,
        image,
    };
    write_json(out, &Ok::<_, String>(part), MAX_INFO)?;
    if let Some(known) = chunk.known {
        write_times(out, known.timeline.display_times().0)?;
        if let Some(captions) = known.captions {
            write_json(out, &captions, MAX_HEADER)?
        }
    }
    if let Some(im) = chunk.image {
        if let Some(info) = im.info {
            let mut buf = Vec::with_capacity(20 * info.blocks.len());
            for block in &info.blocks {
                buf.extend(block.qp.to_le_bytes());
                buf.push(block.large as u8);
                buf.push(block.motion[0].is_some() as u8 | (block.motion[1].is_some() as u8) << 1);
                for m in block.motion {
                    for v in m.unwrap_or_default() {
                        buf.extend(v.to_le_bytes())
                    }
                }
            }
            write_bytes(out, &buf, 20 << 20)?;
        }
        write_bytes(out, &im.pixels, MAX_PICTURE)?;
    }
    let raw = |v: &[f32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>();
    let pcm = &chunk.pcm;
    write_bytes(out, &raw(pcm.as_flattened()), 4096 * 8)?;
    // All channels follow if there are more than two.
    let full = (0..if pcm.wide() { pcm.len() } else { 0 })
        .map(|i| pcm.full(i).unwrap_or(front(pcm[i])))
        .collect::<Vec<_>>();
    write_bytes(out, &raw(full.as_flattened()), 4096 * 32)?;
    out.flush()
}
/// Read a picture. It is RGB or has colours that this card converts, and its
/// length is that of the video.
fn read_picture(
    src: &mut dyn Read,
    size: (usize, usize),
    card: Card,
) -> ResultIo<(Vec<u8>, Option<Planes>)> {
    let pixels = bytes(src, largest(size.0 * size.1))?;
    let planes = planes(&pixels, size).map_err(|_| bad())?;
    if planes.is_some_and(|p| !p.fits(card)) {
        return Err(bad());
    }
    Ok((pixels, planes))
}
/// `size` is nothing without video.
fn part(src: &mut dyn Read, size: Option<(usize, usize)>, card: Card) -> ResultIo<Output> {
    let header: Result<Part, String> = read_json(src, MAX_INFO)?;
    let h = match header {
        Ok(h) => h,
        Err(e) => return Ok(Err(e)),
    };
    let known = h.news.map(|news| read_news(news, src)).transpose()?;
    let image = if let Some((index, field, info)) = h.image {
        let size = size.ok_or_else(bad)?;
        if index > i64::MAX as usize || field.is_some_and(|x| x > 1) {
            return Err(bad());
        }
        let info = info.map(|item| item.read(src)).transpose()?;
        let (pixels, planes) = read_picture(src, size, card)?;
        Some(Image {
            index,
            field,
            info,
            planes,
            pixels,
        })
    } else {
        None
    };
    let raw = bytes(src, 4096 * 8)?;
    if raw.len() % 8 != 0 || (image.is_none() && raw.is_empty() && !h.last) {
        return Err(bad());
    }
    let full = bytes(src, 4096 * 32)?;
    if !full.is_empty() && full.len() != raw.len() * 4 {
        return Err(bad());
    }
    let numbers = |raw: &[u8]| -> ResultIo<Vec<f32>> {
        raw.as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes)
            .map(|v| v.is_finite().then_some(v).ok_or_else(bad))
            .collect()
    };
    let (raw, full) = (numbers(&raw)?, numbers(&full)?);
    let (pairs, all) = (raw.as_chunks().0, full.as_chunks().0);
    let mut pcm = Pcm::from(vec![]);
    if all.is_empty() {
        pcm.extend_from_slice(pairs)
    }
    for (&pair, &all) in pairs.iter().zip(all) {
        pcm.push_full(pair, all)
    }
    Ok(Ok(Chunk {
        known,
        image,
        pcm,
        recovered: h.recovered,
        elapsed: Duration::from_micros(h.micros),
        last: h.last,
    }))
}
const FPS: std::ops::RangeInclusive<f64> = 0.000001..=1_000_000.;
const LENGTH: std::ops::RangeInclusive<f64> = 0.0..=u32::MAX as f64;
const MAX_CAPTIONS: usize = 1024;
fn too_many(tracks: usize, captions: usize, chapters: usize, missing: usize) -> bool {
    tracks > 65536 || captions > MAX_CAPTIONS || chapters > 100_000 || missing > 1_000_000
}
fn valid_size(w: usize, h: usize) -> bool {
    (1..=8192).contains(&w) && (1..=8192).contains(&h)
}
fn validate(m: &Description) -> ResultIo<()> {
    if m.live
        || !m.audio && !m.video
        || (m.video && !valid_size(m.w, m.h))
        || m.w > 8192
        || m.h > 8192
        || m.rate == 0
        || m.rate > 1_536_000
        || !FPS.contains(&m.fps)
        || !LENGTH.contains(&m.duration)
        || !(0.0..=10000.).contains(&m.pixel)
        || m.turns > 3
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

/// The next request for a part. Questions about the rest of the file are
/// answered in between, as a paused player asks for nothing else.
fn wanted(
    input: &mut dyn Read,
    out: &mut dyn Write,
    facts: &mut Option<Receiver<Facts>>,
    wish: &Mutex<Wish>,
) -> ResultIo<Option<(f64, i64)>> {
    loop {
        let pull: Pull = read_json(input, 1024)?;
        if !pull.ask {
            wish.lock().unwrap().card = pull.card;
            return Ok(pull.seek);
        }
        let answer = match facts.as_ref().map(Receiver::try_recv) {
            Some(Err(TryRecvError::Empty)) => Answer::Wait,
            Some(Ok(mut f)) => {
                // Fonts of a film stay in here.
                f.fonts.clear();
                Answer::Done(Some(Box::new(f)))
            }
            _ => Answer::Done(None),
        };
        if !matches!(answer, Answer::Wait) {
            *facts = None
        }
        let mut data = serde_json::to_vec(&answer)?;
        if data.len() > MAX_HEADER {
            data = serde_json::to_vec(&Answer::Done(None))?
        }
        write_bytes(out, &data, MAX_HEADER)?;
        out.flush()?
    }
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
fn serve_cover(file: fs::File, out: &mut dyn Write) -> ResultIo<()> {
    let cover = read_cover(file);
    write_json(out, &cover.as_ref().map(|a| (a.w, a.h)), 128)?;
    if let Some(a) = cover {
        write_bytes(out, &a.data, MAX_PIXELS * 3)?;
    }
    out.flush()
}

fn opening_failed(out: &mut dyn Write, details: Details, err: String) -> ResultIo<()> {
    write_json(
        out,
        &Opened {
            details,
            soon: false,
            description: Err(err),
            end: 0.,
            replay: 0.,
            art: None,
        },
        MAX_HEADER,
    )?;
    out.flush()
}

fn serve_inner(file: fs::File, input: &mut dyn Read, out: &mut dyn Write) -> ResultIo<()> {
    let Start::Media {
        name,
        slide,
        track,
        rest,
    } = read_json(input, 4096)?
    else {
        return serve_cover(file, out);
    };
    let path = Path::new(&name);
    if path.file_name() != Some(path.as_os_str()) || bear_player::network::remote(path) {
        return Err(bad());
    }
    bear_player::system::set_decoder_input(path.to_owned(), file)?;
    let mut opened = Media::playback_soon(path, track);
    let details = bear_player::details(path, opened.as_mut().ok());
    let mut m = match opened {
        Ok(m) => m,
        Err(err) => {
            return opening_failed(out, details, err);
        }
    };
    let still = slide_time(&mut m, path, slide);
    let meta = Description::new(&m, still);
    validate(&meta)?;
    let size = (m.w, m.h);
    let (video, audio) = (meta.video, meta.audio);
    let duration = meta.duration;
    let art = if !meta.video && meta.audio {
        embedded_cover(path)
    } else {
        None
    };
    let (starts, end) = m.timeline.display_times();
    let replay = crate::dsp::replay_db(path)
        .filter(|d| d.is_finite())
        .unwrap_or(0.);
    let opened = Opened {
        details,
        soon: rest && m.partly(),
        description: Ok(meta),
        end,
        replay,
        art: art.as_ref().map(|a| (a.w, a.h)),
    };
    write_json(out, &opened, MAX_HEADER)?;
    write_times(out, starts)?;
    if let Some(art) = art {
        write_bytes(out, &art.data, MAX_PIXELS * 3)?;
    }
    out.flush()?;
    m.enable_recovery();
    let mut span = Span {
        duration,
        soon: m.partly(),
    };
    let mut facts = rest.then(|| m.read_rest(Arc::default())).flatten();
    // The parent requests individual chunks. Waiting for input consumes no
    // decoder time, so the watchdog doesn't punish a user for pausing.
    let wish = Mutex::new(Wish::default());
    let mut seek = wanted(input, out, &mut facts, &wish)?;
    loop {
        let (time, delay) = seek.take().ok_or_else(bad)?;
        // What was sent for the time before may never have arrived.
        let mut told = Told::default();
        let segment = producer::Segment {
            video,
            audio,
            size,
            time,
            delay,
            base: 0,
            live: false,
        };
        let result = segment.produce_segment(&mut m, &mut span, &wish, |mut chunk| {
            told.check(&mut chunk);
            send_part(out, chunk).map_err(|e| e.to_string())?;
            seek = wanted(input, out, &mut facts, &wish).map_err(|e| e.to_string())?;
            Ok(seek.is_none())
        });
        if let Err(e) = result {
            write_json(out, &Err::<Part, _>(e), MAX_INFO)?;
            out.flush()?;
            seek = wanted(input, out, &mut facts, &wish)?;
        }
    }
}
/// Where to tell what becomes known of a file once all of it has been read.
struct Rest {
    tell: Option<Sender<Facts>>,
    source: PathBuf,
    asked: Instant,
}
impl Rest {
    fn waits(&self) -> bool {
        self.tell.is_some()
    }
    /// Ask the worker, if it is time to. Without an answer nothing more will
    /// be known. The next part reports what is wrong with the worker.
    fn ask(&mut self, session: &mut Session, stop: &Arc<AtomicBool>) {
        if !self.waits() || self.asked.elapsed() < ASK {
            return;
        }
        let answer = session.request(STEP, stop, |w, r| {
            let ask = Pull {
                ask: true,
                ..Default::default()
            };
            write_json(w, &ask, 1024)?;
            w.flush()?;
            read_json(r, MAX_HEADER)
        });
        self.asked = Instant::now();
        if let Ok(Answer::Wait) = answer {
            return;
        }
        let tell = self.tell.take();
        if let (Ok(Answer::Done(Some(mut f))), Some(tell)) = (answer, tell)
            && LENGTH.contains(&f.duration)
            && !too_many(
                f.tracks,
                f.captions.len(),
                f.chapters.len(),
                f.missing.len(),
            )
        {
            f.fonts.clear();
            f.details.set_location(&self.source);
            let _ = tell.send(*f);
        }
    }
}
fn relay(
    _temp: Option<bear_player::network::Temp>,
    mut session: Session,
    commands: Receiver<Seek>,
    stop: Arc<AtomicBool>,
    size: Option<(usize, usize)>,
    wish: Arc<Mutex<Wish>>,
    mut rest: Rest,
) {
    loop {
        let mut job = if rest.waits() {
            match commands.recv_timeout(ASK) {
                Ok(job) => job,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    rest.ask(&mut session, &stop);
                    continue;
                }
                Err(_) => return,
            }
        } else {
            let Ok(job) = commands.recv() else { return };
            job
        };
        while let Ok(newer) = commands.try_recv() {
            job = newer;
        }
        let mut seek = Some((job.time, job.delay));
        loop {
            rest.ask(&mut session, &stop);
            // It may have to read the rest of the file first.
            let limit = if rest.waits() { OPEN } else { STEP };
            let card = wish.lock().unwrap().card;
            let pull = Pull {
                seek: seek.take(),
                ask: false,
                card,
            };
            let answer = session.request(limit, &stop, |w, r| {
                write_json(w, &pull, 1024)?;
                w.flush()?;
                part(r, size, card)
            });
            let mut result = match answer {
                Ok(output) => output,
                Err(e) => {
                    let _ = job.output.send(Err(e));
                    return;
                }
            };
            let done = result.as_ref().map_or(true, |chunk| chunk.last);
            // A paused player takes no parts, but wants to know the rest.
            let sent = loop {
                if !rest.waits() {
                    break job.output.send(result).is_ok();
                }
                match job.output.try_send(result) {
                    Ok(()) => break true,
                    Err(TrySendError::Disconnected(_)) => break false,
                    Err(TrySendError::Full(back)) => result = back,
                }
                rest.ask(&mut session, &stop);
                std::thread::sleep(Duration::from_millis(2));
            };
            if !sent || done {
                break;
            }
        }
    }
}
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

/// `more` is false for a reader of a few pictures.
pub(super) fn load(job: &Request, report: &Mutex<Option<Arc<Details>>>, more: bool) -> OpenResult {
    use bear_player::network::{self, Source};
    let remote = network::remote(&job.path);
    let dvd = !remote && is_dvd(&job.path);
    if crate::antivirus::enabled() && dvd {
        return Err("Scan before playback needs a complete file".into());
    }
    let temp = if remote {
        match network::fetch(
            &job.path,
            job.track,
            job.cancel.clone(),
            crate::antivirus::enabled(),
        )? {
            Source::File(temp) => Some(temp),
            Source::Live(mut media) => {
                if crate::antivirus::enabled() {
                    return Err("Cannot scan a live stream".into());
                }
                *report.lock().unwrap() =
                    Some(Arc::new(bear_player::details(&job.path, Some(&mut media))));
                return prepare(media, job);
            }
        }
    } else if dvd {
        let mut m = bear_player::open_interruptible(&job.path, job.track, job.cancel.clone())?;
        *report.lock().unwrap() = Some(Arc::new(bear_player::details(&job.path, Some(&mut m))));
        return prepare(m, job);
    } else {
        None
    };
    let path = temp.as_ref().map_or(job.path.as_path(), |t| t.path());
    let file = crate::antivirus::checked_file(path, &job.cancel)?;
    let mut session = Session::start(&file)?;
    drop(file);
    let init = Start::Media {
        name: path
            .file_name()
            .ok_or("No file name")?
            .to_string_lossy()
            .into_owned(),
        slide: job.slide,
        track: job.track,
        rest: more,
    };
    let mut tell = None;
    let (mut state, commands, stop) = session.request(OPEN, &job.cancel, |w, r| {
        write_json(w, &init, 4096)?;
        w.flush()?;
        let mut open: Opened = read_json(r, MAX_HEADER)?;
        open.details.set_location(&job.path);
        *report.lock().unwrap() = Some(Arc::new(open.details));
        let desc = match open.description {
            Ok(d) => d,
            Err(e) => return Ok(Err(e)),
        };
        validate(&desc)?;
        let timeline = read_timeline(r, open.end)?;
        let (mut state, commands, stop) = Playback::channel(desc, timeline, vec![]);
        state.replay = open.replay.clamp(-100., 100.);
        if open.soon {
            let (tx, facts) = mpsc::channel();
            tell = Some(tx);
            state.facts = Some(facts)
        }
        state.art = open.art.map(|size| read_art(r, size)).transpose()?;
        Ok(Ok((state, commands, stop)))
    })??;
    let size = state.video.then_some((state.w, state.h));
    let wish = state.wish.clone();
    let rest = Rest {
        tell,
        source: job.path.clone(),
        asked: Instant::now(),
    };
    let working = Working::new();
    std::thread::Builder::new()
        .name("bear-ipc".into())
        .spawn(move || {
            let _working = working;
            relay(temp, session, commands, stop, size, wish, rest);
        })
        .map_err(|e| e.to_string())?;
    if !remote && state.audio && !state.video && state.art.is_none() {
        state.art = sibling_cover(job);
    }
    state.seek(0.);
    if remote {
        Ok(state)
    } else {
        Ok(extras(state, &job.path))
    }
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
