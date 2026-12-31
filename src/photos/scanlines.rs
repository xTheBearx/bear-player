//! Build large PNG previews row by row and high-depth HEIF previews in strips.

use super::{index, region::Rect};
use heifer::Image;
use png_codec::{Decoder, Transformations};
use std::io::Cursor;

pub(super) fn available(b: &[u8]) -> bool {
    // Byte 28 is the interlace method in the CRC-checked IHDR chunk.
    b.starts_with(b"\x89PNG") && b.get(28) == Some(&0)
}

struct Format {
    bytes: usize,
    channels: usize,
}

impl Format {
    fn pixel(&self, p: &[u8]) -> [u16; 4] {
        let sample = |i: usize| {
            if self.bytes == 1 {
                u16::from(p[i])
            } else {
                u16::from_be_bytes([p[i * 2], p[i * 2 + 1]])
            }
        };
        let opaque = if self.bytes == 1 { 255 } else { 65535 };
        match self.channels {
            1 => [sample(0), sample(0), sample(0), opaque],
            2 => [sample(0), sample(0), sample(0), sample(1)],
            3 => [sample(0), sample(1), sample(2), opaque],
            _ => [sample(0), sample(1), sample(2), sample(3)],
        }
    }
}

/// Average in premultiplied form to prevent hidden colours leaking into
/// transparent edges. Preserve unmodified samples in native views.
#[derive(Default, Clone)]
struct Average {
    rgb: [u64; 3],
    alpha: u64,
    count: u64,
}

impl Average {
    fn add(&mut self, rgba: [u16; 4]) {
        let alpha = u64::from(rgba[3]);
        for (sum, c) in self.rgb.iter_mut().zip(rgba) {
            *sum += u64::from(c) * alpha;
        }
        self.alpha += alpha;
        self.count += 1;
    }

    fn finish(&mut self) -> [u16; 4] {
        let sums = std::mem::take(self);
        let divide = |v: u64, n: u64| ((v + n / 2) / n.max(1)) as u16;
        let [r, g, b] = sums.rgb.map(|v| divide(v, sums.alpha));
        [r, g, b, divide(sums.alpha, sums.count)]
    }
}

struct Output {
    pixels: Vec<u16>,
    sums: Vec<Average>,
    area: Rect,
    step: usize,
}

impl Output {
    fn new(area: Rect, step: usize) -> Self {
        let cols = area[2].div_ceil(step);
        let rows = area[3].div_ceil(step);
        Self {
            pixels: Vec::with_capacity(4 * cols * rows),
            sums: vec![Average::default(); cols],
            area,
            step,
        }
    }

    fn finish(self, depth: u8) -> Image {
        let w = self.area[2].div_ceil(self.step) as u32;
        let h = self.area[3].div_ceil(self.step) as u32;
        Image::new(w, h, depth, true, self.pixels)
    }

    fn row(&mut self, data: &[u8], y: usize, format: &Format) -> Option<()> {
        let [left, top, width, height] = self.area;
        if y < top {
            return Some(());
        }
        let stride = format.bytes * format.channels;
        let data = data.get(left * stride..(left + width) * stride)?;
        let pixels = data.chunks_exact(stride).map(|p| format.pixel(p));
        if self.step == 1 {
            self.pixels.extend(pixels.flatten());
            return Some(());
        }
        self.reduce(pixels, y - top + 1, height);
        Some(())
    }

    fn reduce<I>(&mut self, pixels: I, rows: usize, height: usize)
    where
        I: Iterator<Item = [u16; 4]>,
    {
        for (x, p) in pixels.enumerate() {
            self.sums[x / self.step].add(p);
        }
        if rows.is_multiple_of(self.step) || rows == height {
            self.pixels
                .extend(self.sums.iter_mut().flat_map(Average::finish));
        }
    }
}

pub(super) fn read(b: &[u8], crop: Option<Rect>) -> Option<Image> {
    let mut decoder = Decoder::new(Cursor::new(b));
    decoder.set_transformations(Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let (color, bits) = reader.output_color_type();
    let info = reader.info();
    let (w, h) = (info.width as usize, info.height as usize);
    let area = crop.unwrap_or([0, 0, w, h]);
    let step = crop.map_or(w.max(h).div_ceil(4096), |_| 1);
    let format = Format {
        bytes: bits as usize / 8,
        channels: color.samples(),
    };
    let mut out = Output::new(area, step);
    for y in 0..area[1] + area[3] {
        index::active()?;
        out.row(reader.next_row().ok()??.data(), y, &format)?;
    }
    reader.finish().ok()?;
    Some(out.finish(bits as u8))
}

/// A grid can be hundreds of megapixels. Decode strips of at most
/// 8 Mi pixels in native precision, retaining box sums between strips.
pub(super) fn grid(
    bytes: &[u8],
    info: heifer::ImageInfo,
    options: &heifer::Options,
) -> Option<Image> {
    let (w, h) = (info.width as usize, info.height as usize);
    let step = w.max(h).div_ceil(4096);
    let mut output = Output::new([0, 0, w, h], step);
    let rows = (8 << 20) / w;
    for y in (0..h).step_by(rows) {
        index::active()?;
        let n = rows.min(h - y);
        let rect = heifer::Region::new(0, y as u32, info.width, n as u32);
        let tile = heifer::decode_region_with_options(bytes, rect, options);
        let image = tile.ok()?;
        if image.bit_depth != info.bit_depth || image.data.len() != n * w * 4 {
            return None;
        }
        let lines = image.data.as_chunks::<4>().0.chunks_exact(w);
        for (i, row) in lines.enumerate() {
            output.reduce(row.iter().copied(), y + i + 1, h);
        }
    }
    Some(output.finish(info.bit_depth))
}

#[test]
fn preview_weights_alpha_and_averages_deep_values() {
    let mut average = Average::default();
    average.add([65535, 0, 0, 0]);
    average.add([0, 10000, 20000, 65535]);
    assert_eq!(average.finish(), [0, 10000, 20000, 32768]);
    average.add([12345; 4]);
    assert_eq!(average.finish(), [12345; 4]);
}
