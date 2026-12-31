//! Set up playback and run the local decoder on a single worker thread.

use super::*;
use producer::Segment;

impl Playback {
    pub(super) fn channel(
        m: Description,
        timeline: bear_player::Timeline,
        fonts: Vec<Arc<Font>>,
    ) -> PlaybackChannel {
        let (tx, commands) = mpsc::channel::<Seek>();
        let stop = Arc::new(AtomicBool::new(false));
        let state = Self {
            metadata: metadata::Pending::new(fonts.len(), m.streamed),
            fresh: false,
            _stop: Stop(stop.clone()),
            tx,
            rx: mpsc::channel().1,
            capacity: m.queue_capacity(),
            origin: 0,
            queue: VecDeque::new(),
            live: m.live,
            duration: m.duration,
            tracks: m.tracks,
            captions: m.captions,
            shown: None,
            info: None,
            dropped: 0,
            recovered: 0,
            end: false,
            failure: None,
            video: m.video,
            still: m.still,
            photo_info: m.photo_info,
            pages: m.pages,
            photo_source: m.photo_source,
            photo: None,
            art: None,
            replay: 0.,
            delay: 0,
            audio: m.audio,
            rate: m.rate,
            w: m.w,
            h: m.h,
            fps: m.fps,
            timeline,
            chapters: m.chapters,
            languages: m.languages,
            fonts,
            first_field: None,
            samples: Pcm::default(),
            wide: false,
            frames: vec![],
            #[cfg(any(windows, target_os = "linux"))]
            direct: None,
            planes: None,
            wish: Arc::default(),
            missing: m.missing,
            notice: m.notice,
            turns: m.turns,
            pixel: m.pixel,
            decode_ms: 0.,
            stalls: 0,
            waiting: true,
        };
        (state, commands, stop)
    }

    fn local_channel(media: &mut Media) -> PlaybackChannel {
        let timeline = if media.is_hls_live() {
            Default::default()
        } else {
            media.timeline.clone()
        };
        let fonts = media
            .take_fonts()
            .into_iter()
            .filter_map(Font::from_bytes)
            .map(Arc::new)
            .collect();
        let desc = Description::new(media, false);
        let channel = Self::channel(desc, timeline, fonts);
        #[cfg(any(windows, target_os = "linux"))]
        if channel.0.video && !channel.0.live && media.photo.is_none() {
            channel.0.wish.lock().unwrap().slots = Some(Arc::default());
        }
        channel
    }

    pub fn new(mut media: Media) -> OpenResult {
        media.enable_recovery();
        let size = (media.w, media.h);
        let (mut state, commands, stop) = Self::local_channel(&mut media);
        let soon = media.partly();
        state.metadata.facts = media.read_rest(stop.clone());
        let decoder = Decoder {
            video: state.video,
            audio: state.audio,
            size,
            span: Span {
                duration: state.duration,
                soon,
            },
            stop,
            wish: state.wish.clone(),
        };
        decoder.spawn(media, commands)?;
        let live = state.live;
        state.live = false;
        state.seek(0.);
        state.live = live;
        Ok(state)
    }
}

struct Decoder {
    video: bool,
    audio: bool,
    size: (usize, usize),
    span: Span,
    stop: Arc<AtomicBool>,
    wish: Arc<Mutex<Wish>>,
}

impl Decoder {
    fn spawn(self, media: Media, commands: Receiver<Seek>) -> Result<(), String> {
        let working = Working::new();
        std::thread::Builder::new()
            .name("bear-decode".into())
            .stack_size(8 << 20)
            .spawn(move || {
                // The file is closed before the count goes down.
                let _working = working;
                self.run(media, commands);
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn run(mut self, mut media: Media, commands: Receiver<Seek>) {
        while let Ok(mut job) = commands.recv() {
            while let Ok(newer) = commands.try_recv() {
                job = newer
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.produce(&mut media, &job)
            }));
            let result = result.unwrap_or_else(|_| Err("The decoder failed".into()));
            if let Err(e) = result {
                let _ = job.output.send(Err(e.into()));
            }
        }
    }

    fn segment(&self, job: &Seek, live: bool) -> Segment {
        Segment {
            video: self.video,
            audio: self.audio,
            size: self.size,
            base: 0,
            live,
            time: job.time,
            delay: job.delay,
        }
    }

    fn produce(&mut self, media: &mut Media, job: &Seek) -> Result<(), String> {
        if media.is_radio() {
            return if self.video {
                self.radio_video(media, job)
            } else {
                radio_audio(media, job)
            };
        }
        if media.is_hls_live() {
            return self.live_stream(media, job);
        }
        let stream = self.segment(job, false);
        stream.produce_segment(media, &mut self.span, &self.wish, |chunk| {
            Ok(job.output.send(Ok(chunk)).is_ok())
        })?;
        Ok(())
    }

    fn live_stream(&self, media: &mut Media, job: &Seek) -> Result<(), String> {
        let mut stream = self.segment(job, true);
        loop {
            let pending = media.prefetch_hls(self.stop.clone())?;
            let duration = if self.video {
                media.segment_frames() as f64 / media.fps
            } else {
                media.duration()
            };
            media.timeline = Default::default();
            let mut span = Span {
                duration,
                soon: false,
            };
            let sent = stream.produce_segment(media, &mut span, &self.wish, |chunk| {
                Ok(job.output.send(Ok(chunk)).is_ok())
            })?;
            if !sent {
                return Ok(());
            }
            stream.base += media.segment_frames();
            let Some(next) = pending.join().map_err(|_| "Segment worker failed")?? else {
                send_end(job);
                return Ok(());
            };
            *media = next;
        }
    }

    fn radio_image(&self, media: &mut Media, index: usize) -> Result<Option<Image>, String> {
        media.keep_planes(self.wish.lock().unwrap().card);
        let Some(pixels) = media.next_rtp_frame()? else {
            return Ok(None);
        };
        Ok(Some(Image {
            index,
            info: media.info.clone(),
            field: media.first_field,
            planes: planes(&pixels, self.size)?,
            pixels,
            ..Image::default()
        }))
    }

    fn radio_video(&self, media: &mut Media, job: &Seek) -> Result<(), String> {
        for index in 0.. {
            let start = Instant::now();
            let image = self.radio_image(media, index)?;
            let last = image.is_none();
            let pcm = if self.audio && !last {
                radio_samples(media, index)?
            } else {
                Pcm::default()
            };
            let chunk = Chunk {
                known: None,
                image,
                pcm,
                recovered: 0,
                elapsed: start.elapsed(),
                last,
            };
            if job.output.send(Ok(chunk)).is_err() || last {
                return Ok(());
            }
        }
        Ok(())
    }
}

fn send_end(job: &Seek) {
    let _ = job.output.send(Ok(Chunk {
        known: None,
        recovered: 0,
        image: None,
        pcm: Pcm::default(),
        elapsed: Duration::ZERO,
        last: true,
    }));
}

fn radio_samples(media: &mut Media, index: usize) -> Result<Pcm, String> {
    let at = |i: usize| (i as f64 * media.rate as f64 / media.fps).round();
    let n = at(index + 1) as usize - at(index) as usize;
    if n > media.rate as usize * 2 {
        return Err("Invalid RTP video interval".into());
    }
    Ok(media.rtp_audio(n)?.into())
}

fn radio_audio(media: &mut Media, job: &Seek) -> Result<(), String> {
    loop {
        let start = Instant::now();
        let next = media.radio_packet()?;
        let last = next.is_none();
        let chunk = Chunk {
            known: None,
            recovered: 0,
            image: None,
            pcm: next.unwrap_or_default(),
            elapsed: start.elapsed(),
            last,
        };
        if job.output.send(Ok(chunk)).is_err() || last {
            return Ok(());
        }
    }
}
