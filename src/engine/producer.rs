//! Produce pictures and PCM for local playback and worker requests.

use super::state::{Chunk, Image, Known, Span, Wish};
use super::validation::planes;
#[cfg(any(windows, target_os = "linux"))]
use super::{direct, slots};
use bear_player::Photo;
use bear_player::{Media, surround::Pcm};
use std::{sync::Mutex, time::Instant};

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

// Shared-surface pictures and reloadable Y4M frames are self-contained.
// Otherwise keep the original frame slot through the synchronous send.
type Prepared = (Image, Option<usize>);

impl Segment {
    fn picture(
        &self,
        media: &mut Media,
        frame: usize,
        wish: &Mutex<Wish>,
        _start: &mut Instant,
    ) -> Result<Prepared, String> {
        #[cfg(any(windows, target_os = "linux"))]
        let slot = direct::reserve(wish, self.live, _start);
        let settings = wish.lock().unwrap();
        media.keep_planes(settings.card);
        media.inspect_frames(settings.inspect);
        media.decode_on_card(settings.decode);
        drop(settings);

        #[cfg(any(windows, target_os = "linux"))]
        if let Some(slot) = slot {
            return self.direct_picture(media, frame, wish, slot);
        }
        media.prepare(frame)?;
        wish.lock().unwrap().device = media.decoding_device();
        self.pixels(media, frame)
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn direct_picture(
        &self,
        media: &mut Media,
        frame: usize,
        wish: &Mutex<Wish>,
        slot: slots::Slot,
    ) -> Result<Prepared, String> {
        let direct = media.prepare_direct(frame)?;
        wish.lock().unwrap().device = media.decoding_device();
        if direct.is_some() {
            return Ok((
                Image {
                    index: self.base + frame,
                    info: media.info.clone(),
                    field: media.first_field,
                    direct,
                    _slot: Some(slot),
                    ..Image::default()
                },
                None,
            ));
        }
        self.pixels(media, frame)
    }

    fn pixels(&self, media: &mut Media, frame: usize) -> Result<Prepared, String> {
        let index = frame.saturating_sub(media.origin()).min(
            media
                .frames
                .len()
                .checked_sub(1)
                .ok_or("Missing video frame")?,
        );
        let mut image = Image {
            index: self.base + frame,
            info: media.info.clone(),
            field: media.first_field,
            planes: planes(&media.frames[index], self.size)?,
            photo: photo_frame(media, index)?,
            #[cfg(any(windows, target_os = "linux"))]
            direct: None,
            #[cfg(any(windows, target_os = "linux"))]
            _slot: None,
            pixels: Vec::new(),
        };
        // Fixed-stride Y4M can always reload the same frame on a seek.
        if media.is_streaming() && media.frames.len() == 1 && !self.audio && media.fixed_video() {
            image.pixels = media.frames.pop().unwrap();
            return Ok((image, None));
        }
        Ok((image, Some(index)))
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
        // The asynchronous queue outlives the decoder's frame window.
        self.produce_borrowed(media, span, wish, |mut chunk, data| {
            if let (Some(image), Some(bytes)) = (&mut chunk.image, data) {
                image.pixels = bytes.to_vec();
            }
            emit(chunk)
        })
    }

    /// In the worker the write finishes before the decoder can advance.
    /// Borrow from the frame window, retaining it for repeats and recovery.
    pub(super) fn produce_borrowed(
        &self,
        media: &mut Media,
        span: &mut Span,
        wish: &Mutex<Wish>,
        mut emit: impl FnMut(Chunk, Option<&[u8]>) -> Result<bool, String>,
    ) -> Result<bool, String> {
        let mut cursor = Cursor::seek(self, media, span)?;
        loop {
            let (chunk, last, slot) = cursor.next(media, span, wish)?;
            let pixels = match slot {
                Some(i) => Some(media.frames.get(i).ok_or("Missing video frame")?.as_slice()),
                None => None,
            };
            if !emit(chunk, pixels)? {
                return Ok(false);
            }
            if last {
                return Ok(true);
            }
        }
    }
}

/// One picture can span multiple PCM chunks. Track the audio and video
/// positions independently while fetching more of a partially indexed file.
struct Cursor<'a> {
    stream: &'a Segment,
    sample: usize,
    frame: usize,
    rate: f64,
    need_image: bool,
    news: Option<Known>,
}

impl<'a> Cursor<'a> {
    fn seek(stream: &'a Segment, media: &mut Media, span: &mut Span) -> Result<Self, String> {
        if media.partly() {
            media.reach(stream.time)?;
            span.duration = media.duration();
        }
        let rate = media.rate as f64;
        Ok(Self {
            stream,
            sample: (stream.time * rate) as usize,
            frame: media.timeline.frame(stream.time, media.fps),
            rate,
            need_image: stream.video,
            // The last update may never have arrived.
            news: span.soon.then(|| Known::new(media, 0)),
        })
    }

    fn follow(&mut self, media: &mut Media, span: &mut Span) -> Result<(), String> {
        if media.partly() {
            let late = (-self.stream.delay).max(0) as usize;
            let moved = media.follow(self.frame, self.sample + late)?;
            self.frame = self.frame.saturating_add_signed(moved);
            self.news = Some(Known::new(media, moved));
            span.duration = media.duration();
        }
        Ok(())
    }

    fn interval(&mut self, media: &Media, duration: f64) -> f64 {
        let next_frame = if self.stream.video {
            media.timeline.start(self.frame + 1, media.fps)
        } else {
            duration
        };
        let mut until = next_frame.min(duration);
        if self.stream.audio {
            until = until.min((self.sample + CHUNK_SAMPLES) as f64 / self.rate);
        }
        self.need_image = self.stream.video && until >= next_frame;
        if self.need_image && until < duration {
            self.frame += 1;
        }
        until
    }

    fn next_picture(
        &self,
        media: &mut Media,
        wish: &Mutex<Wish>,
        start: &mut Instant,
    ) -> Result<(Option<Image>, Option<usize>), String> {
        if !self.need_image {
            return Ok((None, None));
        }
        let (image, slot) = self.stream.picture(media, self.frame, wish, start)?;
        Ok((Some(image), slot))
    }

    fn next(
        &mut self,
        media: &mut Media,
        span: &mut Span,
        wish: &Mutex<Wish>,
    ) -> Result<(Chunk, bool, Option<usize>), String> {
        let mut start = Instant::now();
        self.follow(media, span)?;
        let (image, slot) = self.next_picture(media, wish, &mut start)?;
        let until = self.interval(media, span.duration);
        let pcm = if self.stream.audio {
            self.stream
                .samples(media, &mut self.sample, until, span.duration)?
        } else {
            Pcm::default()
        };
        let last = until >= span.duration;
        let chunk = Chunk {
            known: self.news.take(),
            recovered: media.recovered,
            image,
            pcm,
            elapsed: start.elapsed(),
            last: last && !self.stream.live,
        };
        Ok((chunk, last, slot))
    }
}

#[cfg(test)]
fn two_frames() -> (Media, Span, Segment) {
    let raw = b"YUV4MPEG2 W2 H1 F2:1 Cmono\nFRAME\n\x10\xebFRAME\n\xeb\x10";
    let media = Media::decode(raw).unwrap();
    let span = Span {
        duration: media.duration(),
        soon: false,
    };
    let segment = Segment {
        video: true,
        audio: false,
        size: (2, 1),
        time: 0.,
        delay: 0,
        base: 7,
        live: false,
    };
    (media, span, segment)
}

#[test]
fn segment_reports_final_frame_once_and_honours_cancellation() {
    let (mut media, mut span, mut segment) = two_frames();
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

#[test]
fn long_picture_is_sent_only_once_during_multiple_audio_chunks() {
    let (mut media, mut span, mut segment) = two_frames();
    media.rate = 16_384;
    segment.audio = true;
    // Delay the audio past the end to supply silence without a sound file.
    segment.delay = 16_384;
    let mut chunks = Vec::new();
    segment
        .produce_segment(&mut media, &mut span, &Mutex::default(), |chunk| {
            chunks.push((chunk.image.map(|im| im.index), chunk.pcm.len(), chunk.last));
            Ok(true)
        })
        .unwrap();
    assert_eq!(
        chunks,
        [
            (Some(7), 4096, false),
            (None, 4096, false),
            (Some(8), 4096, false),
            (None, 4096, true),
        ]
    );
}

#[test]
fn worker_borrows_the_decoder_window_even_across_repeated_requests() {
    let (mut media, mut span, segment) = two_frames();
    let expected = media.frames[0].as_ptr();
    let wish = Mutex::default();
    for _ in 0..2 {
        let sent = segment
            .produce_borrowed(&mut media, &mut span, &wish, |chunk, bytes| {
                assert_eq!(bytes.unwrap().as_ptr(), expected);
                assert!(chunk.image.unwrap().pixels.is_empty());
                Ok(false)
            })
            .unwrap();
        assert!(!sent);
    }
    let original = media.frames[0].clone();
    segment
        .produce_segment(&mut media, &mut span, &wish, |chunk| {
            let bytes = chunk.image.unwrap().pixels;
            assert_ne!(bytes.as_ptr(), expected);
            assert_eq!(bytes, original);
            Ok(false)
        })
        .unwrap();
}
