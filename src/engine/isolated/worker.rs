//! Serve the read-only file supplied by the parent, one request at a time.
use super::{
    frames::{Part, Told, send_part, write_times},
    wire::{
        Answer, MAX_HEADER, MAX_INFO, MAX_PIXELS, Opened, Pull, ResultIo, Start, bad, read_json,
        validate, write_bytes, write_json,
    },
};
use crate::engine::{
    metadata::{embedded_cover, read_cover, slide_time},
    producer,
    state::{Description, Span, Wish},
};
use bear_player::{Details, Facts, Media};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, TryRecvError},
    },
};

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
            let mut settings = wish.lock().unwrap();
            settings.card = pull.card;
            settings.inspect = pull.inspect;
            return Ok(pull.seek);
        }

        send_facts(out, facts)?;
    }
}
fn send_facts(out: &mut dyn Write, facts: &mut Option<Receiver<Facts>>) -> ResultIo<()> {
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

    out.flush()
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

pub(super) fn serve_inner(
    file: fs::File,
    input: &mut dyn Read,
    out: &mut dyn Write,
) -> ResultIo<()> {
    let Start::Media {
        name,
        slide,
        choice,
        rest,
    } = read_json(input, 4096)?
    else {
        return serve_cover(file, out);
    };
    let path = decoder_path(&name, file)?;
    let (opened, details) = choice.open(path);
    let mut m = match opened {
        Ok(m) => m,
        Err(err) => return opening_failed(out, details, err),
    };

    let start = Presentation {
        path,
        slide,
        rest,
        details,
    };
    let mut stream = start.open(&mut m, out)?;
    stream.play(m, input, out)
}
fn decoder_path(name: &str, file: fs::File) -> ResultIo<&Path> {
    let path = Path::new(name);
    if path.file_name() != Some(path.as_os_str()) || bear_player::network::remote(path) {
        return Err(bad());
    }
    bear_player::system::set_decoder_input(path.to_owned(), file)?;
    Ok(path)
}

struct Presentation<'a> {
    path: &'a Path,
    slide: f64,
    rest: bool,
    details: Details,
}
impl Presentation<'_> {
    fn open(self, m: &mut Media, out: &mut dyn Write) -> ResultIo<Stream> {
        let still = slide_time(m, self.path, self.slide);
        let meta = Description::new(m, still);
        validate(&meta)?;
        let size = (m.w, m.h);
        let (video, audio) = (meta.video, meta.audio);
        let duration = meta.duration;
        let rest = self.rest;
        self.send_opening(out, m, meta)?;
        m.enable_recovery();
        let span = Span {
            duration,
            soon: m.partly(),
        };
        let facts = rest.then(|| m.read_rest(Arc::default())).flatten();
        Ok(Stream {
            span,
            facts,
            video,
            audio,
            size,
        })
    }
    fn send_opening(self, out: &mut dyn Write, m: &Media, meta: Description) -> ResultIo<()> {
        let path = self.path;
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
            details: self.details,
            soon: self.rest && m.partly(),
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
        out.flush()
    }
}

struct Stream {
    span: Span,
    facts: Option<Receiver<Facts>>,
    video: bool,
    audio: bool,
    size: (usize, usize),
}
impl Stream {
    fn segment(&self, (time, delay): (f64, i64)) -> producer::Segment {
        producer::Segment {
            video: self.video,
            audio: self.audio,
            size: self.size,
            time,
            delay,
            base: 0,
            live: false,
        }
    }
    fn play(&mut self, mut m: Media, input: &mut dyn Read, out: &mut dyn Write) -> ResultIo<()> {
        // The parent requests individual chunks. Waiting for input consumes no
        // decoder time, so the watchdog doesn't punish a user for pausing.
        let wish = Mutex::new(Wish::default());
        let mut seek = wanted(input, out, &mut self.facts, &wish)?;
        loop {
            let segment = self.segment(seek.take().ok_or_else(bad)?);
            // What was sent for the time before may never have arrived.
            let mut told = Told::default();
            let result =
                segment.produce_borrowed(&mut m, &mut self.span, &wish, |mut chunk, pixels| {
                    told.check(&mut chunk);
                    send_part(out, chunk, pixels).map_err(|e| e.to_string())?;
                    seek = wanted(input, out, &mut self.facts, &wish).map_err(|e| e.to_string())?;
                    Ok(seek.is_none())
                });
            if let Err(e) = result {
                write_json(out, &Err::<Part, _>(e), MAX_INFO)?;
                out.flush()?;
                seek = wanted(input, out, &mut self.facts, &wish)?;
            }
        }
    }
}
