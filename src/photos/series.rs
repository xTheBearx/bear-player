//! Decode WebP, HEIF, AVIF, PNG/APNG and TIFF, including timed canvases.

use super::{Animation, Kind, Media, Photo, budget, index, scanlines};
use heifer::{Image, Options};

fn options() -> Options {
    Options::new()
        .with_max_threads(1)
        .with_max_pixels(8192 * 8192)
        .with_max_memory_bytes(crate::binary::LIMIT as u64 * 2)
}

pub(super) fn decode(kind: Kind, b: &[u8], playback: bool) -> Option<Media> {
    if kind == Kind::Png {
        crate::png::verify(b)?;
    }
    let info = heifer::read_info(b).ok()?;
    let turn = orientation(kind, b).unwrap_or(1);
    if info.has_sequence {
        budget(info.width, info.height, info.bit_depth, 1)?;
        return Series::new(turn).play(b, info.bit_depth, playback);
    }
    let fits = budget(info.width, info.height, info.bit_depth, 1).is_some();
    if !fits && playback {
        return preview(b, turn, info);
    }
    if !fits {
        return None;
    }
    if info.bit_depth == 8 {
        return flat(heifer::decode_rgba8(b, &options()).ok()?, turn);
    }
    single(heifer::decode_with_options(b, &options()).ok()?, turn)
}

fn single(image: Image, turn: u16) -> Option<Media> {
    let mut series = Series::new(turn);
    series.push(image, 5.)?;
    series.finish()
}

/// Compact the decoder's own byte buffer, avoiding an intermediate
/// RGBA16 frame for ordinary 8-bit stills.
pub(super) fn flat(image: Image<u8>, turn: u16) -> Option<Media> {
    index::active()?;
    budget(image.width, image.height, 8, 1)?;
    let mut frame = upright(image, turn);
    let (w, h) = (frame.width as usize, frame.height as usize);
    let mut m = Media::default();
    m.dimensions(w, h, 0.2)?;
    let data = &mut frame.data;
    if data.len() != 4 * w * h {
        return None;
    }
    let mut photo = Photo {
        depth: 8,
        ..Photo::default()
    };
    if frame.has_alpha && data.iter().skip(3).step_by(4).any(|&v| v < 255) {
        photo.alpha = data.iter().skip(3).step_by(4).copied().collect();
    }
    for i in 0..w * h {
        data.copy_within(4 * i..4 * i + 3, 3 * i);
    }
    data.truncate(w * h * 3);
    m.frames.push(frame.data);
    m.push_photo(photo);
    Some(m)
}

fn preview(b: &[u8], turn: u16, info: heifer::ImageInfo) -> Option<Media> {
    let (w, h, depth) = (info.width, info.height, info.bit_depth);
    let pixels = u64::from(w) * u64::from(h);
    if pixels == 0 || pixels > 1 << 28 || w.max(h) > 65535 || depth > 16 {
        return None;
    }
    let mut media = if scanlines::available(b) {
        single(scanlines::read(b, None)?, turn)?
    } else if depth > 8 && &info.item_type.0 == b"grid" {
        single(scanlines::grid(b, info, &options())?, turn)?
    } else if depth > 8 && w.max(h) <= 8192 {
        // Keep the precision of a large high-depth photo. Reduce it
        // before orientation, colour conversion and worker transfer.
        let image = heifer::decode_with_options(b, &options()).ok()?;
        single(half(image)?, turn)?
    } else {
        // Grid decoders accumulate directly from tiles into the preview.
        let opts = heifer::PreviewOptions::new(4096, 4096)
            .with_decode_options(options())
            .with_to_srgb(false);
        flat(heifer::decode_preview_rgba8(b, &opts).ok()?, turn)?
    };
    let (w, h) = (w as usize, h as usize);
    let source = super::region::upright((w, h), turn as usize);
    media.photos.source = Some(source);
    Some(media)
}

fn half(mut image: Image) -> Option<Image> {
    let (w, h) = (image.width as usize, image.height as usize);
    if image.data.len() != 4 * w * h {
        return None;
    }
    let mut pos = 0;
    for y in (0..h).step_by(2) {
        index::active()?;
        for x in (0..w).step_by(2) {
            let i = (y * w + x) * 4;
            let dx = usize::from(x + 1 < w) * 4;
            let dy = usize::from(y + 1 < h) * 4 * w;
            for c in 0..4 {
                let sample = |k: usize| u32::from(image.data[i + k + c]);
                let v = sample(0) + sample(dx) + sample(dy) + sample(dx + dy);
                image.data[pos] = ((v + 2) / 4) as u16;
                pos += 1;
            }
        }
    }
    image.width = image.width.div_ceil(2);
    image.height = image.height.div_ceil(2);
    image.data.truncate(pos);
    image.data.shrink_to_fit();
    Some(image)
}

pub(super) fn region(kind: Kind, b: &[u8], rect: [usize; 4]) -> Option<Media> {
    use super::region::{encoded, upright};
    if kind == Kind::Png {
        crate::png::verify(b)?;
    }
    let info = heifer::read_info(b).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    if info.has_sequence || w.max(h) > 65535 || w * h > 1 << 28 {
        return None;
    }
    let turn = orientation(kind, b).unwrap_or(1);
    let source = upright((w, h), turn as usize);
    let crop = encoded(rect, (w, h), turn as usize)?;
    let [x, y, w, h] = crop.map(|v| v as u32);
    let image = if scanlines::available(b) {
        scanlines::read(b, Some(crop))?
    } else if matches!(kind, Kind::Avif | Kind::Heif) {
        let area = heifer::Region::new(x, y, w, h);
        heifer::decode_region_with_options(b, area, &options()).ok()?
    } else {
        let image = heifer::decode_with_options(b, &options()).ok()?;
        image.into_cropped(x, y, w, h)
    };
    if (image.width, image.height) != (w, h) {
        return None;
    }
    let mut media = single(image, turn)?;
    media.photos.source = Some(source);
    Some(media)
}

fn orientation(kind: Kind, bytes: &[u8]) -> Option<u16> {
    use heifer_isobmff::boxes::Property;
    if kind == Kind::Tiff {
        return heifer::Exif::parse(bytes)?.orientation();
    }
    if matches!(kind, Kind::Avif | Kind::Heif) {
        // The container's transforms were applied by the decoder. Phones
        // sometimes duplicate the same rotation in EXIF.
        let file = heifer::HeifFile::parse(bytes).ok()?;
        let mut props = file.item_properties(file.primary_id).ok()?;
        use Property::{Mirror, Rotation};
        if props.any(|p| matches!(p, Rotation(_) | Mirror(_))) {
            return None;
        }
    }
    heifer::read_metadata(bytes)
        .ok()?
        .exif_fields()?
        .orientation()
}

fn upright<T: heifer::Sample>(image: Image<T>, orientation: u16) -> Image<T> {
    match orientation {
        2 => image.mirror(false),
        3 => image.rotate_ccw(2),
        4 => image.mirror(true),
        5 => image.mirror(false).rotate_ccw(1),
        6 => image.rotate_ccw(3),
        7 => image.mirror(false).rotate_ccw(3),
        8 => image.rotate_ccw(1),
        _ => image,
    }
}

/// Replay from the start on backward seeks to rebuild composition and
/// reference state. A failed decode invalidates the cursor, never the
/// previously displayed frame.
fn stream<I>(bytes: &[u8], turn: u16, delays: I) -> Option<Media>
where
    I: ExactSizeIterator<Item = f64>,
{
    use std::{io::Cursor, sync::Arc};
    let source: Arc<[u8]> = bytes.into();
    let open = move || {
        let cursor = Cursor::new(source.clone());
        heifer::decode_sequence_reader_with_options(cursor, &options()).ok()
    };
    let mut reader = open()?;
    if reader.len() != delays.len() {
        return None;
    }
    let mut next = 0;
    Animation::start(delays, move |i| {
        if i < next {
            reader = open()?;
            next = 0;
        }
        while next < i {
            index::active()?;
            next += 1;
            reader.next()?.ok()?;
        }
        index::active()?;
        next += 1;
        single(reader.next()?.ok()?, turn)
    })
}

pub(super) struct Series {
    media: Media,
    orientation: u16,
    times: Vec<f64>,
    elapsed: f64,
}

impl Series {
    pub(super) fn new(orientation: u16) -> Self {
        Self {
            media: Media::default(),
            orientation,
            times: Vec::new(),
            elapsed: 0.,
        }
    }

    fn play(mut self, b: &[u8], depth: u8, playback: bool) -> Option<Media> {
        let timing = heifer::read_sequence(b).ok()??;
        let size = (timing.width, timing.height);
        let count = timing.frames.len();
        if Animation::needed(size, depth, count, playback)? {
            let delays = timing.frames.into_iter().map(|t| t.duration);
            return stream(b, self.orientation, delays);
        }
        budget(size.0, size.1, depth, count)?;
        let stream = heifer::decode_sequence_with_options(b, &options());
        let mut frames = stream.ok()?;
        if frames.len() != timing.frames.len() {
            return None;
        }
        for t in timing.frames {
            index::active()?;
            self.push(frames.next()?.ok()?, t.duration)?;
        }
        self.finish()
    }

    pub(super) fn push(&mut self, frame: Image, delay: f64) -> Option<()> {
        index::active()?;
        let count = self.times.len() + 1;
        budget(frame.width, frame.height, frame.bit_depth, count)?;
        let pixels = frame.width as usize * frame.height as usize;
        if frame.data.len() != 4 * pixels || !delay.is_finite() || delay < 0. {
            return None;
        }
        let frame = upright(frame, self.orientation);
        let (w, h) = (frame.width as usize, frame.height as usize);
        let m = &mut self.media;
        if let Some(first) = &m.photo {
            if (m.w, m.h, first.depth) != (w, h, frame.bit_depth) {
                return None;
            }
        } else {
            m.dimensions(w, h, 0.2)?;
        }
        let (rgb, photo) = split(frame);
        m.frames.push(rgb);
        m.push_photo(photo);
        self.times.push(self.elapsed);
        self.elapsed += if delay == 0. { 0.1 } else { delay };
        Some(())
    }

    pub(super) fn finish(mut self) -> Option<Media> {
        index::active()?;
        let m = &mut self.media;
        if self.times.len() > 1 {
            m.fps = self.times.len() as f64 / self.elapsed;
            let times = crate::timing::Timeline::from_display_times;
            m.timeline = times(self.times, self.elapsed)?;
        }
        m.photo.as_ref()?;
        Some(self.media)
    }
}

fn split(mut frame: Image) -> (Vec<u8>, Photo) {
    let max = u32::from(frame.max_value());
    let mut photo = Photo {
        depth: frame.bit_depth,
        ..Photo::default()
    };
    let rgb = frame.to_rgb8();
    if frame.has_alpha {
        let scale = |v: &u16| ((u32::from(*v) * 255 + max / 2) / max) as u8;
        photo.alpha = frame.data.iter().skip(3).step_by(4).map(scale).collect();
        if photo.alpha.iter().all(|&a| a == 255) {
            photo.alpha = Vec::new();
        }
    }
    if frame.bit_depth > 8 {
        if max != 65535 {
            for v in &mut frame.data {
                *v = ((u32::from(*v) * 65535 + max / 2) / max) as u16;
            }
        }
        photo.rgba16 = frame.data.into();
    }
    (rgb, photo)
}

#[test]
fn all_orientations_keep_pixels_and_opacity_together() {
    let pixels = (1..=6).flat_map(|n| [n, 0, 0, n]).collect();
    let source = Image::new(3, 2, 8, true, pixels);
    for (i, expected) in [
        [1, 2, 3, 4, 5, 6],
        [3, 2, 1, 6, 5, 4],
        [6, 5, 4, 3, 2, 1],
        [4, 5, 6, 1, 2, 3],
        [1, 4, 2, 5, 3, 6],
        [4, 1, 5, 2, 6, 3],
        [6, 3, 5, 2, 4, 1],
        [3, 6, 2, 5, 1, 4],
    ]
    .into_iter()
    .enumerate()
    {
        let mut seq = Series::new(i as u16 + 1);
        seq.push(source.clone(), 5.).unwrap();
        let media = seq.finish().unwrap();
        assert_eq!(media.w, if i < 4 { 3 } else { 2 });
        assert_eq!(media.photo.unwrap().alpha, expected);
        assert!(media.frames[0].iter().step_by(3).copied().eq(expected));
    }
}

#[test]
fn half_resolution_retains_word_precision_and_odd_edges() {
    let rgba = [1001, 1003, 2011, 1005, 1007, 2015, 3001, 3003, 4001]
        .into_iter()
        .flat_map(|n| [n, 0, 0, 65535])
        .collect();
    let reduced = half(Image::new(3, 3, 16, true, rgba)).unwrap();
    let m = single(reduced, 1).unwrap();
    let photo = m.photo.unwrap();
    assert_eq!(photo.depth, 16);
    let red: Vec<_> = photo.rgba16.iter().step_by(4).copied().collect();
    assert_eq!(red, [1004, 2013, 3002, 4001]);
}
