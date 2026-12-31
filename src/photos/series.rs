//! Decode WebP, HEIF, AVIF, PNG/APNG and TIFF, including timed canvases.

use super::{Kind, Media, Photo, budget, index};
use heifer::{Image, Options};

pub(super) fn decode(kind: Kind, bytes: &[u8]) -> Option<Media> {
    if kind == Kind::Png {
        crate::png::verify(bytes)?;
    }
    let info = heifer::read_info(bytes).ok()?;
    budget(info.width, info.height, info.bit_depth, 1)?;
    let options = Options::new()
        .with_max_threads(1)
        .with_max_pixels(8192 * 8192)
        .with_max_memory_bytes(crate::LIMIT as u64 * 2);
    let mut series = Series::new(orientation(kind, bytes).unwrap_or(1));
    if info.has_sequence {
        series.play(bytes, &options, info.bit_depth)?;
    } else {
        series.push(heifer::decode_with_options(bytes, &options).ok()?, 5.)?;
    }
    series.finish()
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

fn upright(image: Image, orientation: u16) -> Image {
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

    fn play(&mut self, b: &[u8], opts: &Options, depth: u8) -> Option<()> {
        let timing = heifer::read_sequence(b).ok()??;
        budget(timing.width, timing.height, depth, timing.frames.len())?;
        let stream = heifer::decode_sequence_with_options(b, opts);
        let mut frames = stream.ok()?;
        if frames.len() != timing.frames.len() {
            return None;
        }
        for t in timing.frames {
            index::active()?;
            self.push(frames.next()?.ok()?, t.duration)?;
        }
        Some(())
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
            let times = crate::Timeline::from_display_times;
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
