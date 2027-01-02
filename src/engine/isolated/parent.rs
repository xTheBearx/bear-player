//! Relay desktop commands to one decoder and keep its downloaded input alive.
use super::{
    frames::{part, read_timeline},
    photo::{self, Layout},
    wire::{
        Answer, LENGTH, MAX_HEADER, Opened, Pull, ResultIo, Start, bad, bytes, read_json, too_many,
        valid_size, validate, write_json,
    },
};
use crate::engine::{
    metadata::{cover_files, extras, prepare},
    state::{Art, OpenResult, Output, Playback, PlaybackChannel, Request, Seek, Wish, Working},
};
use crate::isolation::{OPEN, STEP, Session};
use crate::playback_failure::Failure;
use bear_player::network::{self, Source, Temp};
use bear_player::{Details, Facts, Media, text::extension};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::AtomicBool,
        mpsc::{self, Receiver, Sender, SyncSender, TrySendError},
    },
    time::{Duration, Instant},
};

/// How often the parent asks whether all of the file has been read.
const ASK: Duration = Duration::from_millis(250);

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

        self.report(answer);
    }
    fn report(&mut self, answer: Result<Answer, Failure>) {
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
            if tell.send(*f).is_ok() {
                crate::wake::notify();
            }
        }
    }
}

struct Relay {
    session: Session,
    commands: Receiver<Seek>,
    stop: Arc<AtomicBool>,
    layout: Option<Layout>,
    wish: Arc<Mutex<Wish>>,
    rest: Rest,
    // Drop the temporary file after closing the decoder session.
    _temp: Option<Temp>,
}
impl Relay {
    fn run(mut self) {
        while let Some(job) = self.next_job() {
            if !self.segment(job) {
                break;
            }
        }
    }
    fn next_job(&mut self) -> Option<Seek> {
        loop {
            let mut job = if self.rest.waits() {
                match self.commands.recv_timeout(ASK) {
                    Ok(job) => job,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        self.rest.ask(&mut self.session, &self.stop);
                        continue;
                    }
                    Err(_) => return None,
                }
            } else {
                self.commands.recv().ok()?
            };
            while let Ok(newer) = self.commands.try_recv() {
                job = newer;
            }
            return Some(job);
        }
    }
    fn segment(&mut self, job: Seek) -> bool {
        let mut seek = Some((job.time, job.delay));
        loop {
            let result = match self.request(seek.take()) {
                Ok(output) => output,
                Err(e) => {
                    let _ = job.output.send(Err(e));
                    return false;
                }
            };
            let done = result.as_ref().map_or(true, |chunk| chunk.last);
            if !self.deliver(&job.output, result) || done {
                return true;
            }
        }
    }
    fn request(&mut self, seek: Option<(f64, i64)>) -> Result<Output, Failure> {
        self.rest.ask(&mut self.session, &self.stop);
        let limit = if self.rest.waits() { OPEN } else { STEP };
        let settings = self.wish.lock().unwrap();
        let card = settings.card;
        let pull = Pull {
            seek,
            ask: false,
            card,
            inspect: settings.inspect,
        };
        drop(settings);
        self.session.request(limit, &self.stop, |w, r| {
            write_json(w, &pull, 1024)?;
            w.flush()?;
            part(r, self.layout, card, &self.wish)
        })
    }
    /// Keep asking for metadata while the paused player is not reading chunks.
    fn deliver(&mut self, output: &SyncSender<Output>, mut result: Output) -> bool {
        loop {
            if !self.rest.waits() {
                return output.send(result).is_ok();
            }
            match output.try_send(result) {
                Ok(()) => return true,
                Err(TrySendError::Disconnected(_)) => return false,
                Err(TrySendError::Full(back)) => result = back,
            }
            self.rest.ask(&mut self.session, &self.stop);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
type Report = Mutex<Option<Arc<Details>>>;
/// `more` is false for a reader of a few pictures.
pub(in crate::engine) fn load(job: &Request, report: &Report, more: bool) -> OpenResult {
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
            Source::Live(media) => {
                if crate::antivirus::enabled() {
                    return Err("Cannot scan a live stream".into());
                }

                return in_process(*media, job, report);
            }
        }
    } else if dvd {
        let media = bear_player::open_interruptible(&job.path, job.track, job.cancel.clone())?;
        return in_process(media, job, report);
    } else {
        None
    };
    start(job, report, temp, more)
}
fn in_process(mut media: Media, job: &Request, report: &Report) -> OpenResult {
    *report.lock().unwrap() = Some(Arc::new(bear_player::details(&job.path, Some(&mut media))));
    prepare(media, job)
}
fn start(job: &Request, report: &Report, temp: Option<Temp>, more: bool) -> OpenResult {
    let remote = temp.is_some();
    let path = temp.as_ref().map_or(job.path.as_path(), |t| t.path());
    let file = crate::antivirus::checked_file(path, &job.cancel)?;
    let session = Session::start(&file)?;
    drop(file);
    let init = photo::begin(job, path, more)?;

    let opening = Opening {
        job,
        report,
        tell: None,
        layout: None,
    };
    let mut state = opening.connect(session, init, temp)?;
    if !remote && state.source.audio && !state.source.video && state.output.art.is_none() {
        state.output.art = sibling_cover(job);
    }
    state.seek(0.);
    if remote {
        Ok(state)
    } else {
        Ok(extras(state, &job.path))
    }
}

impl Relay {
    fn launch(self) -> Result<(), String> {
        let working = Working::new();
        std::thread::Builder::new()
            .name("bear-ipc".into())
            .spawn(move || {
                let _working = working;

                self.run();
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}
struct Opening<'a> {
    job: &'a Request,
    report: &'a Report,
    tell: Option<Sender<Facts>>,
    layout: Option<Layout>,
}
impl Opening<'_> {
    fn connect(mut self, mut session: Session, init: Start, temp: Option<Temp>) -> OpenResult {
        let (state, commands, stop) = session.request(OPEN, &self.job.cancel, |w, r| {
            write_json(w, &init, 4096)?;
            w.flush()?;
            self.read(r)
        })??;
        let relay = Relay {
            session,
            commands,
            stop,
            layout: self.layout,
            wish: state.wish.clone(),
            rest: Rest {
                tell: self.tell,
                source: self.job.path.clone(),
                asked: Instant::now(),
            },
            _temp: temp,
        };
        relay.launch()?;
        Ok(state)
    }

    fn read(&mut self, r: &mut dyn Read) -> ResultIo<Result<PlaybackChannel, String>> {
        let mut open: Opened = read_json(r, MAX_HEADER)?;
        open.details.set_location(&self.job.path);
        *self.report.lock().unwrap() = Some(Arc::new(open.details));
        let desc = match open.description {
            Ok(d) => d,
            Err(e) => return Ok(Err(e)),
        };
        validate(&desc)?;
        self.layout = Layout::new(&desc)?;
        let timeline = read_timeline(r, open.end)?;
        let (mut state, commands, stop) = Playback::channel(desc, timeline, vec![]);
        state.metadata.isolated = true;
        state.replay = open.replay.clamp(-100., 100.);
        if open.soon {
            let (tx, facts) = mpsc::channel();
            self.tell = Some(tx);
            state.metadata.facts = Some(facts)
        }
        state.output.art = open.art.map(|size| read_art(r, size)).transpose()?;
        Ok(Ok((state, commands, stop)))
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
