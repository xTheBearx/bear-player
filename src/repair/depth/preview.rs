// Decode a matching pair of pictures before creating any repair outputs.
use super::*;
use crate::{Media, codec::Picture, color, hevc::probe::Plan};

/// Two RGB24 frames, in display order, resized to the same dimensions.
#[derive(Debug)]
pub struct RepairPreview {
    /// Shared preview width in pixels.
    pub width: usize,
    /// Shared preview height in pixels.
    pub height: usize,
    /// Packed RGB24 image produced by interpreting the source as 8-bit.
    pub eight: Vec<u8>,
    /// Packed RGB24 image produced by interpreting the source as 10-bit.
    pub ten: Vec<u8>,
}

const NO_PAIR: &str = "Cannot preview two intact interpretations of this video";

type Preview = Result<RepairPreview, String>;
type Progress<'a> = &'a (dyn Fn(String) + Sync);
/// Read the damaged recording without creating, modifying or saving files.
pub fn preview_repair(damaged: &Path, options: RepairOptions<'_>) -> Preview {
    let report = options.report;
    index::interruptible(options.cancel, || {
        let map = scan_file(damaged, report).ok_or(STOP)?;
        let mut input = open(damaged)?;
        let mut ranges: Vec<_> = map.islands.iter().collect();
        ranges.sort_by_key(|s| std::cmp::Reverse(s.covered));
        for island in ranges.into_iter().take(6) {
            index::active().ok_or(STOP)?;
            let sample = if island.shape == Shape::Hevc {
                Sample::read(&mut input, &Codec::Hevc, &island.pieces)
            } else {
                wrap::preview_sample(damaged, island)
            };
            if let Some(sample) = sample
                && let Some(pair) = render(&sample, &map, report)
            {
                return Ok(pair);
            }
        }
        index::active().ok_or(STOP)?;
        Err(NO_PAIR.into())
    })
}

type Pair = Option<RepairPreview>;
fn render(sample: &Sample, map: &Map, report: Progress<'_>) -> Pair {
    let list = std::slice::from_ref(sample);
    let v = guess::video(&Codec::Hevc, list, &map.notes, report)?;
    let mut plan = *v.inferred?;
    if !matches!(plan.depth, 8 | 10) {
        return None;
    }
    report("Comparing 8-bit and 10-bit pictures…".into());
    hdr::apply(&mut plan, sample, map);
    let packet = sample.pictures(&Codec::Hevc, 1).pop()?;
    plan.depth = 8;
    let (width, height, eight) = decode(&plan, &packet)?;
    plan.depth = 10;
    let (w, h, ten) = decode(&plan, &packet)?;
    (w == width && h == height).then_some(RepairPreview {
        width,
        height,
        eight,
        ten,
    })
}

fn decode(plan: &Plan, packet: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    index::active()?;
    let mut t = Track::new(Codec::Hevc, "");
    t.nal = 4;
    t.private = boxes::hevc(&plan.sets(), plan.depth)?;
    let mut media = Media::default();
    let mut pic = Picture::new(&mut media, &t)?;
    if !pic.packet(&mut media, packet)? {
        return None;
    }
    let [seen, intact] = pic.slices();
    let (w, h) = (media.w, media.h);
    let frame = media.frames.pop()?;
    let valid = w > 0 && h > 0 && frame.len() == w * h * 3;
    if seen == 0 || seen != intact || !valid {
        return None;
    }
    let n = w.div_ceil(1280).max(h.div_ceil(720));
    let size = (w.div_ceil(n), h.div_ceil(n));
    let rgb = color::resize(&frame, (w, h), size);
    Some((size.0, size.1, rgb))
}
