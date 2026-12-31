//! Produce pictures and PCM for local playback and worker requests.

use super::*;
use bear_player::Photo;

/// The colours of a picture, unless it is RGB. What follows relies on the size
/// of the picture, and the graphics card reads it without looking.
pub(super) fn planes(pixels: &[u8], (w, h): (usize, usize)) -> Result<Option<Planes>, String> {
    let planes = Planes::read(pixels, w, h);
    if planes.is_none() && pixels.len() != w * h * 3 {
        return Err("A picture does not have the size of the video".into());
    }
    Ok(planes)
}

const CHUNK_SAMPLES: usize = 4096;

/// One seek within a file or within the current segment of a live stream.
/// The base counts frames from earlier segments. Delay is in PCM samples.
pub(super) struct Segment {
    pub video: bool,
    pub audio: bool,
    pub size: (usize, usize),
    pub time: f64,
    pub delay: i64,
    pub base: usize,
    pub live: bool,
}

fn rtp_samples(media: &Media, index: usize) -> usize {
    let at = |i: usize| (i as f64 * media.rate as f64 / media.fps).round();
    at(index + 1) as usize - at(index) as usize
}

fn radio_video(
    media: &mut Media,
    job: &Seek,
    audio: bool,
    size: (usize, usize),
    wish: &Mutex<Wish>,
) -> Result<(), String> {
    for index in 0.. {
        let start = Instant::now();
        media.keep_planes(wish.lock().unwrap().card);
        let image = match media.next_rtp_frame()? {
            Some(pixels) => Some(Image {
                index,
                info: media.info.clone(),
                field: media.first_field,
                planes: planes(&pixels, size)?,
                pixels,
                ..Image::default()
            }),
            None => None,
        };
        let last = image.is_none();
        let pcm = if audio && !last {
            let n = rtp_samples(media, index);
            if n > media.rate as usize * 2 {
                return Err("Invalid RTP video interval".into());
            }
            media.rtp_audio(n)?.into()
        } else {
            Pcm::default()
        };
        if job
            .output
            .send(Ok(Chunk {
                known: None,
                image,
                pcm,
                recovered: 0,
                elapsed: start.elapsed(),
                last,
            }))
            .is_err()
            || last
        {
            return Ok(());
        }
    }
    Ok(())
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

pub(super) fn produce(
    media: &mut Media,
    job: &Seek,
    ((video, audio), size): ((bool, bool), (usize, usize)),
    known: &mut Span,
    stop: &Arc<AtomicBool>,
    wish: &Mutex<Wish>,
) -> Result<(), String> {
    if media.is_radio() {
        return if video {
            radio_video(media, job, audio, size, wish)
        } else {
            radio_audio(media, job)
        };
    }
    let live = media.is_hls_live();
    let mut base = 0;
    loop {
        let pending = if live {
            Some(media.prefetch_hls(stop.clone())?)
        } else {
            None
        };
        let duration = if live && video {
            media.segment_frames() as f64 / media.fps
        } else if live {
            media.duration()
        } else {
            known.duration
        };
        if live {
            media.timeline = Default::default();
        }
        // One segment of a live stream is complete.
        let mut segment = Span {
            duration,
            soon: false,
        };
        let span = if live { &mut segment } else { &mut *known };

        let stream = Segment {
            video,
            audio,
            size,
            base,
            live,
            time: job.time,
            delay: job.delay,
        };
        let sent = stream.produce_segment(media, span, wish, |chunk| {
            Ok(job.output.send(Ok(chunk)).is_ok())
        })?;
        if !sent || !live {
            return Ok(());
        }
        base += media.segment_frames();
        if let Some(next) = pending
            .unwrap()
            .join()
            .map_err(|_| "Segment worker failed")??
        {
            *media = next;
            continue;
        }
        let _ = job.output.send(Ok(Chunk {
            known: None,
            recovered: 0,
            image: None,
            pcm: Pcm::default(),
            elapsed: Duration::ZERO,
            last: true,
        }));
        return Ok(());
    }
}

fn photo_frame(m: &Media, index: usize) -> Result<Option<Photo>, String> {
    let Some(first) = &m.photo else {
        return Ok(None);
    };
    let p = m.photo_at(index).ok_or("Missing photo data")?;
    if p.depth != first.depth {
        return Err("Image depth changed during playback".into());
    }
    Ok(Some(p.clone()))
}

impl Segment {
    fn picture(
        &self,
        media: &mut Media,
        frame: usize,
        wish: &Mutex<Wish>,
        _start: &mut Instant,
    ) -> Result<Image, String> {
        #[cfg(any(windows, target_os = "linux"))]
        let slot = direct::reserve(wish, self.live, _start);
        let settings = wish.lock().unwrap();
        media.keep_planes(settings.card);
        media.decode_on_card(settings.decode);
        drop(settings);

        #[cfg(any(windows, target_os = "linux"))]
        if let Some(slot) = slot {
            let direct = media.prepare_direct(frame)?;
            wish.lock().unwrap().device = media.decoding_device();
            if direct.is_some() {
                return Ok(Image {
                    index: self.base + frame,
                    info: media.info.clone(),
                    field: media.first_field,
                    direct,
                    _slot: Some(slot),
                    ..Image::default()
                });
            }
            return self.pixels(media, frame);
        }
        media.prepare(frame)?;
        wish.lock().unwrap().device = media.decoding_device();
        self.pixels(media, frame)
    }

    fn pixels(&self, media: &mut Media, frame: usize) -> Result<Image, String> {
        let index = frame.saturating_sub(media.origin()).min(
            media
                .frames
                .len()
                .checked_sub(1)
                .ok_or("Missing video frame")?,
        );
        Ok(Image {
            index: self.base + frame,
            info: media.info.clone(),
            field: media.first_field,
            planes: planes(&media.frames[index], self.size)?,
            photo: photo_frame(media, index)?,
            #[cfg(any(windows, target_os = "linux"))]
            direct: None,
            #[cfg(any(windows, target_os = "linux"))]
            _slot: None,
            // Fixed-stride Y4M can always reload the same frame on a seek.
            pixels: if media.is_streaming()
                && media.frames.len() == 1
                && !self.audio
                && media.fixed_video()
            {
                media.frames.pop().unwrap()
            } else {
                media.frames[index].clone()
            },
        })
    }

    fn samples(
        &self,
        media: &mut Media,
        sample: &mut usize,
        until: f64,
        duration: f64,
    ) -> Result<Pcm, String> {
        let mut pcm = Pcm::default();
        let rate = media.rate as f64;
        let end = ((until * rate).ceil() as usize).min(*sample + CHUNK_SAMPLES);
        while *sample < end {
            let source = *sample as i64 - self.delay;
            if source < 0 || source as f64 >= duration * rate {
                pcm.push([0.; 2])
            } else {
                let pair = media.sample(source as usize)?;
                match media.full(source as usize) {
                    Some(all) => pcm.push_full(pair, all),
                    None => pcm.push(pair),
                }
            }
            *sample += 1;
        }

        Ok(pcm)
    }

    pub(super) fn produce_segment(
        &self,
        media: &mut Media,
        span: &mut Span,
        wish: &Mutex<Wish>,
        mut emit: impl FnMut(Chunk) -> Result<bool, String>,
    ) -> Result<bool, String> {
        let Self {
            video,
            audio,
            time,
            delay,
            live,
            ..
        } = *self;
        if media.partly() {
            media.reach(time)?;
            span.duration = media.duration()
        }
        let rate = media.rate as f64;
        let mut sample = (time * rate) as usize;
        let mut frame = media.timeline.frame(time, media.fps);
        let mut need_image = video;
        // The last one may never have arrived.
        let mut news = span.soon.then(|| Known::new(media, 0));
        loop {
            let mut start = Instant::now();
            if media.partly() {
                let late = (-delay).max(0) as usize;
                let moved = media.follow(frame, sample + late)?;
                frame = frame.saturating_add_signed(moved);
                news = Some(Known::new(media, moved));
                span.duration = media.duration()
            }
            let duration = span.duration;
            let image = if need_image {
                Some(self.picture(media, frame, wish, &mut start)?)
            } else {
                None
            };
            let next_frame = if video {
                media.timeline.start(frame + 1, media.fps)
            } else {
                duration
            };
            let mut until = next_frame.min(duration);
            if audio {
                until = until.min((sample + CHUNK_SAMPLES) as f64 / rate)
            }
            let pcm = if audio {
                self.samples(media, &mut sample, until, duration)?
            } else {
                Pcm::default()
            };
            let last = until >= duration;
            let chunk = Chunk {
                known: news.take(),
                recovered: media.recovered,
                image,
                pcm,
                elapsed: start.elapsed(),
                last: last && !live,
            };
            if !emit(chunk)? {
                return Ok(false);
            }
            if last {
                return Ok(true);
            }
            need_image = video && until >= next_frame;
            if need_image {
                frame += 1
            }
        }
    }
}

#[test]
fn segment_reports_final_frame_once_and_honours_cancellation() {
    let raw = b"YUV4MPEG2 W2 H1 F2:1 Cmono\nFRAME\n\x10\xebFRAME\n\xeb\x10";
    let mut media = Media::decode(raw).unwrap();
    let mut span = Span {
        duration: media.duration(),
        soon: false,
    };
    let mut segment = Segment {
        video: true,
        audio: false,
        size: (2, 1),
        time: 0.,
        delay: 0,
        base: 7,
        live: false,
    };
    let wish = Mutex::default();
    let mut frames = Vec::new();
    let complete = segment
        .produce_segment(&mut media, &mut span, &wish, |chunk| {
            frames.push((chunk.image.unwrap().index, chunk.last));
            Ok(true)
        })
        .unwrap();
    assert!(complete);
    assert_eq!(frames, [(7, false), (8, true)]);
    segment.live = true;
    segment.time = 0.5;
    let cancelled = segment
        .produce_segment(&mut media, &mut span, &wish, |chunk| {
            assert_eq!(chunk.image.unwrap().index, 8);
            assert!(!chunk.last);
            Ok(false)
        })
        .unwrap();
    assert!(!cancelled);
}
