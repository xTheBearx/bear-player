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
};
type ResultIo<T> = io::Result<T>;
const MAX_HEADER: usize = 12 << 20;
const MAX_INFO: usize = 1 << 16;
const MAX_PIXELS: usize = 8192 * 8192;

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
    b.resize(n, 0);
    src.read_exact(&mut b)?;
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
    },
}
#[derive(Serialize, Deserialize)]
struct Opened {
    details: Details,
    description: Result<Description, String>,
    end: f64,
    replay: f32,
    art: Option<(usize, usize)>,
}
#[derive(Serialize, Deserialize)]
struct Pull {
    seek: Option<(f64, i64)>,
}
#[derive(Serialize, Deserialize)]
struct Part {
    recovered: u64,
    last: bool,
    micros: u64,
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
        let mut raw = bytes(src, self.count * 20)?;
        if raw.len() != self.count * 20 {
            return Err(bad());
        }
        for row in raw.chunks_exact_mut(20) {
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
fn send_part(out: &mut dyn Write, chunk: Chunk) -> ResultIo<()> {
    let image = chunk.image.as_ref().map(|im| {
        (
            im.index,
            im.field,
            im.info.as_deref().map(Inspector::describe),
        )
    });
    let part = Part {
        recovered: chunk.recovered,
        last: chunk.last,
        micros: chunk.elapsed.as_micros() as u64,
        image,
    };
    write_json(out, &Ok::<_, String>(part), MAX_INFO)?;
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
        write_bytes(out, &im.pixels, MAX_PIXELS * 3)?;
    }
    let mut samples = Vec::with_capacity(chunk.pcm.len() * 8);
    for pair in chunk.pcm {
        for v in pair {
            samples.extend(v.to_le_bytes())
        }
    }
    write_bytes(out, &samples, 4096 * 8)?;
    out.flush()
}
fn part(src: &mut dyn Read, frame_bytes: usize) -> ResultIo<Output> {
    let header: Result<Part, String> = read_json(src, MAX_INFO)?;
    let h = match header {
        Ok(h) => h,
        Err(e) => return Ok(Err(e)),
    };
    let image = if let Some((index, field, info)) = h.image {
        if frame_bytes == 0 || index > i64::MAX as usize || field.is_some_and(|x| x > 1) {
            return Err(bad());
        }
        let info = info.map(|item| item.read(src)).transpose()?;
        let pixels = bytes(src, frame_bytes)?;
        if pixels.len() != frame_bytes {
            return Err(bad());
        }
        Some(Image {
            index,
            field,
            info,
            planes: None,
            pixels,
        })
    } else {
        None
    };
    let raw = bytes(src, 4096 * 8)?;
    if raw.len() % 8 != 0 || (image.is_none() && raw.is_empty() && !h.last) {
        return Err(bad());
    }
    let mut pcm = Vec::with_capacity(raw.len() / 8);
    for row in raw.chunks_exact(8) {
        let pair = [
            f32::from_le_bytes(row[..4].try_into().unwrap()),
            f32::from_le_bytes(row[4..].try_into().unwrap()),
        ];
        if !pair.iter().all(|n| n.is_finite()) {
            return Err(bad());
        }
        pcm.push(pair);
    }
    Ok(Ok(Chunk {
        image,
        pcm,
        recovered: h.recovered,
        elapsed: Duration::from_micros(h.micros),
        last: h.last,
    }))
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
        || !(0.000001..=1_000_000.).contains(&m.fps)
        || !(0.0..=u32::MAX as f64).contains(&m.duration)
        || !(0.0..=10000.).contains(&m.pixel)
        || m.turns > 3
        || m.tracks > 65536
        || m.captions.len() > 1024
        || m.chapters.len() > 100_000
        || m.missing.len() > 1_000_000
    {
        return Err(bad());
    }
    Ok(())
}

pub(crate) fn serve(
    file: fs::File,
    mut input: impl Read,
    mut out: impl Write,
) -> Result<(), String> {
    serve_inner(file, &mut input, &mut out).map_err(|e| e.to_string())
}
fn serve_inner(file: fs::File, input: &mut dyn Read, out: &mut dyn Write) -> ResultIo<()> {
    let Start::Media { name, slide, track } = read_json(input, 4096)? else {
        let cover = read_cover(file);
        write_json(out, &cover.as_ref().map(|a| (a.w, a.h)), 128)?;
        if let Some(a) = cover {
            write_bytes(out, &a.data, MAX_PIXELS * 3)?;
        }
        return out.flush();
    };
    let path = Path::new(&name);
    if path.file_name() != Some(path.as_os_str()) || bear_player::network::remote(path) {
        return Err(bad());
    }
    bear_player::system::set_decoder_input(path.to_owned(), file)?;
    let mut opened = Media::playback_track(path, track);
    let details = bear_player::details(path, opened.as_mut().ok());
    let mut m = match opened {
        Ok(m) => m,
        Err(err) => {
            write_json(
                out,
                &Opened {
                    details,
                    description: Err(err),
                    end: 0.,
                    replay: 0.,
                    art: None,
                },
                MAX_HEADER,
            )?;
            return out.flush();
        }
    };
    let still = slide_time(&mut m, path, slide);
    let meta = Description::new(&m, still);
    validate(&meta)?;
    let size = (m.w, m.h);
    let has = (meta.video, meta.audio);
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
        description: Ok(meta),
        end,
        replay,
        art: art.as_ref().map(|a| (a.w, a.h)),
    };
    write_json(out, &opened, MAX_HEADER)?;
    let times: Vec<u8> = starts.iter().flat_map(|t| t.to_le_bytes()).collect();
    write_bytes(out, &times, 8 * 4_000_000)?;
    if let Some(art) = art {
        write_bytes(out, &art.data, MAX_PIXELS * 3)?;
    }
    out.flush()?;
    m.enable_recovery();
    // The parent requests individual chunks. Waiting for input consumes no
    // decoder time, so the watchdog doesn't punish a user for pausing.
    let wish = Mutex::new(Wish::default());
    let mut pull: Pull = read_json(input, 1024)?;
    loop {
        let (time, delay) = pull.seek.take().ok_or_else(bad)?;
        let result = produce_segment(
            &mut m,
            has,
            size,
            duration,
            time,
            delay,
            0,
            false,
            &wish,
            |chunk| {
                send_part(out, chunk).map_err(|e| e.to_string())?;
                pull = read_json(input, 1024).map_err(|e| e.to_string())?;
                Ok(pull.seek.is_none())
            },
        );
        if let Err(e) = result {
            write_json(out, &Err::<Part, _>(e), MAX_INFO)?;
            out.flush()?;
            pull = read_json(input, 1024)?;
        }
    }
}
fn relay(
    _temp: Option<bear_player::network::Temp>,
    mut session: Session,
    commands: Receiver<Seek>,
    stop: Arc<AtomicBool>,
    frame_bytes: usize,
) {
    while let Ok(mut job) = commands.recv() {
        while let Ok(newer) = commands.try_recv() {
            job = newer;
        }
        let mut seek = Some((job.time, job.delay));
        loop {
            let answer = session.request(STEP, &stop, |w, r| {
                write_json(w, &Pull { seek: seek.take() }, 1024)?;
                w.flush()?;
                part(r, frame_bytes)
            });
            let result = match answer {
                Ok(output) => output,
                Err(e) => {
                    let _ = job.output.send(Err(e));
                    return;
                }
            };
            let done = result.as_ref().map_or(true, |chunk| chunk.last);
            if job.output.send(result).is_err() || done {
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
pub(super) fn load(job: &Request, report: &Mutex<Option<Arc<Details>>>) -> OpenResult {
    use bear_player::network::{self, Source};
    let remote = network::remote(&job.path);
    // Disc titles span multiple VOBs. Live transports own sockets and
    // cannot be represented by a single read-only file.
    let dvd = !remote
        && (extension(&job.path) == "ifo"
            || (extension(&job.path) == "dvd"
                && job
                    .path
                    .parent()
                    .is_some_and(|p| extension(p) == "ifo" && p.is_file())));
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
    };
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
        let times = bytes(r, 4_000_000 * 8)?;
        if times.len() % 8 != 0 {
            return Err(bad());
        }
        let timeline = bear_player::Timeline::from_display_times(
            times
                .chunks_exact(8)
                .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
                .collect(),
            open.end,
        )
        .ok_or_else(bad)?;
        let (mut state, commands, stop) = Playback::channel(desc, timeline, vec![]);
        state.replay = open.replay.clamp(-100., 100.);
        state.art = open.art.map(|size| read_art(r, size)).transpose()?;
        Ok(Ok((state, commands, stop)))
    })??;
    let frame_bytes = if state.video {
        state.w * state.h * 3
    } else {
        0
    };
    let working = Working::new();
    std::thread::Builder::new()
        .name("bear-ipc".into())
        .spawn(move || {
            let _working = working;
            relay(temp, session, commands, stop, frame_bytes);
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_incomplete_or_oversized_worker_messages() {
        for n in [0, 2, 5, u32::MAX] {
            let data = (n as u32).to_le_bytes();
            assert!(part(&mut &data[..], 3).is_err());
        }
        let mut data = Vec::new();
        let chunk = Chunk {
            image: Some(Image {
                info: None,
                index: 0,
                field: None,
                planes: None,
                pixels: vec![1, 2],
            }),
            recovered: 0,
            pcm: vec![],
            elapsed: Duration::ZERO,
            last: true,
        };
        send_part(&mut data, chunk).unwrap();
        assert!(part(&mut data.as_slice(), 3).is_err());
    }
    #[test]
    fn playback_data_roundtrip() {
        let mut b = Vec::new();
        let info = bear_player::FrameInfo {
            kind: "P",
            cols: 1,
            depth: 8,
            crop: [0, 0],
            bytes: 5,
            blocks: vec![bear_player::BlockInfo {
                qp: 20,
                motion: [None, Some([21, -7])],
                large: true,
            }],
        };
        let c = Chunk {
            image: Some(Image {
                index: 7,
                field: None,
                info: Some(Arc::new(info)),
                planes: None,
                pixels: vec![8, 7, 6],
            }),
            pcm: vec![[0.25, -0.9]],
            last: true,
            recovered: 2,
            elapsed: Duration::from_micros(43),
        };
        send_part(&mut b, c).unwrap();
        let c = part(&mut b.as_slice(), 3).unwrap().unwrap();
        assert_eq!(c.pcm, [[0.25, -0.9]]);
        assert_eq!(
            c.image.unwrap().info.unwrap().blocks[0].motion,
            [None, Some([21, -7])]
        );
        assert!(c.last);
    }
}
#[cfg(all(test, target_os = "linux"))]
#[path = "../../tests/fixtures/mod.rs"]
mod fixtures;
#[cfg(all(test, target_os = "linux"))]
mod process_tests {
    use super::*;

    #[test]
    #[ignore = "requires BEAR_TEST_WORKER pointing at the desktop executable"]
    fn compressed_files_match_the_local_decoder() {
        assert!(enabled());
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "progressive.jpg",
            "mp42.mkv",
            "parts.mp4",
            "full.h264",
            "he.m4a",
        ] {
            let path = dir.path().join(name);
            fs::write(&path, fixtures::fixture(name)).unwrap();
            let mut reference = Media::playback(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
            let report = Mutex::default();
            let mut worker = load(
                &Request {
                    slide: 5.,
                    cancel: Arc::default(),
                    path,
                    track: 0,
                    reply: mpsc::channel().0,
                },
                &report,
            )
            .unwrap_or_else(|e| panic!("{name}: {e}"));
            let details = report.into_inner().unwrap().unwrap();
            assert_eq!(details.get("File", "Folder"), dir.path().to_str());
            let start = Instant::now();
            while !worker.poll(0.).unwrap_or_else(|e| panic!("{name}: {e}")) {
                assert!(start.elapsed() < Duration::from_secs(20), "{name}");
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(
                (worker.w, worker.h, worker.rate),
                (reference.w, reference.h, reference.rate),
                "{name}"
            );
            if worker.video {
                reference.prepare(0).unwrap();
                assert!(worker.frames[0] == reference.frames[0], "{name}");
            }
            if worker.audio {
                assert_eq!(
                    worker.sample(0),
                    Some(reference.sample(0).unwrap()),
                    "{name}"
                );
            }
        }
    }

    // Pass an absolute path to the built player. A test harness cannot
    // supply its own executable because libtest replaces main.
    #[test]
    #[ignore = "requires BEAR_TEST_WORKER pointing at the desktop executable"]
    fn worker_file_seek_error_and_recovery() {
        assert!(enabled());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("movie.y4m");
        let mut data = b"YUV4MPEG2 W4 H4 F25:1 Cmono\n".to_vec();
        for value in 16..=115u8 {
            data.extend_from_slice(b"FRAME\n");
            data.extend([value; 16]);
        }
        fs::write(&path, &data).unwrap();
        let mut m = super::super::for_preview(&path).unwrap();
        let expected = Media::decode(&data).unwrap();
        for index in [0, 92, 15, 50, 99, 0] {
            let t = index as f64 / 25.;
            m.seek(t);
            let start = Instant::now();
            while !m.poll(t).unwrap() {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::yield_now();
            }
            assert_eq!(m.frames[0], expected.frames[index]);
        }
        drop(m);
        fs::write(&path, b"YUV4MPEG2 W4 H4").unwrap();
        assert!(super::super::for_preview(&path).is_err());
        let mut wave = b"RIFF".to_vec();
        let bytes = 8192u32 * 2;
        wave.extend((36 + bytes).to_le_bytes());
        wave.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wave.extend(48000u32.to_le_bytes());
        wave.extend(96000u32.to_le_bytes());
        wave.extend(b"\x02\0\x10\0data");
        wave.extend(bytes.to_le_bytes());
        for n in 0..8192i16 {
            wave.extend(n.to_le_bytes());
        }
        let audio = dir.path().join("notes.wav");
        fs::write(&audio, &wave).unwrap();
        let mut m = super::super::for_preview(&audio).unwrap();
        let start = Instant::now();
        while !m.poll(0.).unwrap() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
        assert_eq!(m.sample(1000), Some([1000. / 32768.; 2]));
        assert!(!m.video && m.audio);
    }
    #[test]
    #[ignore = "requires BEAR_TEST_WORKER pointing at the desktop executable"]
    fn worker_deadline_and_cancellation() {
        assert!(enabled());
        let input = fs::File::open(std::env::current_exe().unwrap()).unwrap();
        for cancelled in [false, true] {
            let mut s = Session::start(&input).unwrap();
            let start = Instant::now();
            let cancel = Arc::new(AtomicBool::new(cancelled));
            // With no open request, the child waits for the first command.
            let e = s
                .request(Duration::from_millis(250), &cancel, |_, r| {
                    r.read_exact(&mut [0])
                })
                .unwrap_err();
            assert!(start.elapsed() < Duration::from_secs(4));
            assert!(
                e.contains(if cancelled { "cancelled" } else { "time limit" }),
                "{e}"
            );
        }
    }
}
