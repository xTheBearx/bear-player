//! Select a Windows icon or read a Targa raster, including RLE images.

use super::{Kind, Media, Series, budget};
use crate::{le, short};
use image::{
    DynamicImage, ImageDecoder,
    codecs::{ico::IcoDecoder, tga::TgaDecoder},
};
use std::io::Cursor;

pub(super) fn icon_header(b: &[u8]) -> bool {
    let count = short(b, 4).unwrap_or(0);
    count > 0
        && b.get(9) == Some(&0)
        && le(b, 14).is_some_and(|size| size > 0)
        && le(b, 18).is_some_and(|start| start >= 6 + 16 * count)
}

pub(super) fn targa_header(b: &[u8], hinted: bool) -> bool {
    // Old TGA has no signature. Require a plausible layout and a file
    // hint, the 2.0 footer or an exact uncompressed payload size.
    if b.len() < 18
        || !matches!((b[1], b[2]), (0, 2 | 3 | 10 | 11) | (1, 1 | 9))
        || !matches!(b[16], 8 | 15 | 16 | 24 | 32)
        || b[17] & 0xc0 != 0
    {
        return false;
    }
    let w = short(b, 12).unwrap_or_default();
    let h = short(b, 14).unwrap_or_default();
    let footer = b.ends_with(b"TRUEVISION-XFILE.\0");
    w > 0 && h > 0 && (hinted || footer || exact_payload(b, w * h))
}

// With no filename or footer, accept only a complete standalone raster.
fn exact_payload(b: &[u8], pixels: usize) -> bool {
    let bytes = (b[16] as usize).div_ceil(8);
    let offset = 18 + b[0] as usize;
    if b[1] != 0 || offset >= b.len() {
        return false;
    }
    if b[2] <= 3 {
        return offset + pixels * bytes == b.len();
    }
    let mut at = offset;
    let mut count = 0;
    while at < b.len() && count < pixels {
        let n = usize::from(b[at] & 127) + 1;
        count += n;
        let samples = if b[at] >= 128 { 1 } else { n };
        at += 1 + bytes * samples;
    }
    count == pixels && at == b.len()
}

pub(super) fn decode(kind: Kind, b: &[u8]) -> Option<Media> {
    let src = Cursor::new(b);
    match kind {
        Kind::Ico => read(IcoDecoder::new(src).ok()?),
        Kind::Tga => read(TgaDecoder::new(src).ok()?),
        _ => None,
    }
}

fn read(mut decoder: impl ImageDecoder) -> Option<Media> {
    let (w, h) = decoder.dimensions();
    budget(w, h, 8, 1)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(crate::LIMIT as u64);
    decoder.set_limits(limits).ok()?;
    let pixels = DynamicImage::from_decoder(decoder).ok()?.into_rgba8();
    let data = pixels.into_raw().into_iter().map(u16::from).collect();
    let mut series = Series::new(1);
    series.push(heifer::Image::new(w, h, 8, true, data), 5.)?;
    series.finish()
}
