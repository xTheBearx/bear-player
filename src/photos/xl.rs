//! Render JPEG XL keyframes with their native orientation and tick rate.

use super::{Animation, Media, Series, budget, index};
use heifer::Image;
use jxl_oxide::{AllocTracker, JxlImage};

pub(super) fn decode(b: &[u8], playback: bool) -> Option<Media> {
    let file = JxlImage::builder()
        .alloc_tracker(AllocTracker::with_limit(crate::binary::LIMIT))
        .read(b)
        .ok()?;
    let count = file.num_loaded_keyframes();
    let meta = &file.image_header().metadata;
    let depth = meta.bit_depth.bits_per_sample().min(16) as u8;
    let size = (file.width(), file.height());
    if !file.is_loading_done() || file.pixel_format().has_black() {
        return None;
    }
    let tick = meta.animation.as_ref().map_or(0., |a| {
        f64::from(a.tps_denominator) / f64::from(a.tps_numerator)
    });
    if Animation::needed(size, depth, count, playback)? {
        return stream(file, count, tick, depth);
    }
    budget(size.0, size.1, depth, count)?;
    // JPEG XL's orientation is already applied by the image stream.
    let mut series = Series::new(1);
    for i in 0..count {
        index::active()?;
        let frame = file.render_frame(i).ok()?;
        let duration = tick * f64::from(frame.duration());
        series.push(canvas(&frame, depth, count)?, duration)?;
    }
    series.finish()
}

fn stream(file: JxlImage, count: usize, tick: f64, depth: u8) -> Option<Media> {
    let mut delays = Vec::with_capacity(count);
    for i in 0..count {
        delays.push(f64::from(file.frame_header(i)?.duration) * tick);
    }
    Animation::start(delays.into_iter(), move |i| {
        index::active()?;
        let frame = file.render_frame(i).ok()?;
        let mut series = Series::new(1);
        series.push(canvas(&frame, depth, 1)?, 5.)?;
        series.finish()
    })
}

fn canvas(frame: &jxl_oxide::Render, depth: u8, count: usize) -> Option<Image> {
    let mut stream = frame.stream();
    let (width, height) = (stream.width(), stream.height());
    budget(width, height, depth, count)?;
    let channels = stream.channels() as usize;
    if !(1..=4).contains(&channels) {
        return None;
    }
    let mut data = Vec::with_capacity(width as usize * height as usize * 4);
    let mut row = vec![0u16; width as usize * channels];
    for _ in 0..height {
        index::active()?;
        if stream.write_to_buffer(&mut row) != row.len() {
            return None;
        }
        for p in row.chunks_exact(channels) {
            data.extend(pixel(p, depth));
        }
    }
    let alpha = channels.is_multiple_of(2);
    Some(Image::new(width, height, depth, alpha, data))
}

fn pixel(p: &[u16], depth: u8) -> [u16; 4] {
    let max = (1u32 << depth) - 1;
    let rgba = match *p {
        [y] => [y, y, y, 65535],
        [y, a] => [y, y, y, a],
        [r, g, b] => [r, g, b, 65535],
        _ => [p[0], p[1], p[2], p[3]],
    };
    rgba.map(|v| ((u32::from(v) * max + 32767) / 65535) as u16)
}
