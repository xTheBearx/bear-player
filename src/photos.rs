//! Recognize standalone pictures before probing audio and video streams.

use crate::{Media, binary::LIMIT, images, index};
use std::{io::Read, path::Path, sync::Arc};

mod animation;
pub(crate) use animation::Animation;
mod colors;
mod jpeg;
mod pages;
pub(super) use jpeg::deep_jpeg;
mod raster;
pub(crate) mod region;
mod scanlines;
mod series;
mod xl;

use series::Series;

/// Samples alongside the RGB8 display frame. Alpha is straight, never
/// premultiplied. Deep samples use the full 0..=65535 range in RGBA order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Photo {
    /// Sample precision in bits per component.
    pub depth: u8,
    /// Straight 8-bit alpha values in pixel order, empty if unavailable.
    pub alpha: Vec<u8>,
    /// Shared full-range RGBA samples, empty if deep data is unavailable.
    pub rgba16: Arc<[u16]>,
}

#[derive(Default)]
pub(crate) struct State {
    more: Vec<Photo>,
    pub(crate) animation: Option<Animation>,
    pages: Option<(usize, usize)>,
    pub(crate) source: Option<(usize, usize)>,
    info: Vec<String>,
}

impl Media {
    /// Short descriptions of this image's colour and capture metadata.
    pub fn photo_info(&self) -> &[String] {
        &self.photos.info
    }

    /// Page index and count, in directory order. The index starts at zero.
    pub fn photo_pages(&self) -> (usize, usize) {
        self.photos.pages.unwrap_or((0, 1))
    }

    /// Native upright size when playback renders a reduced preview.
    pub fn photo_source(&self) -> Option<(usize, usize)> {
        self.photos.source
    }

    /// Borrow additional photo samples by zero-based buffered frame index.
    /// Returns `None` if the image lacks such data at that index.
    pub fn photo_at(&self, i: usize) -> Option<&Photo> {
        if i == 0 {
            self.photo.as_ref()
        } else {
            self.photos.more.get(i - 1)
        }
    }

    pub(crate) fn push_photo(&mut self, photo: Photo) {
        if self.photo.is_some() {
            self.photos.more.push(photo);
        } else {
            self.photo = Some(photo);
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Kind {
    Webp,
    Heif,
    Avif,
    Png,
    Tiff,
    Jxl,
    Ico,
    Tga,
    Jpeg,
    Bmp,
    Gif,
}

pub(super) fn targa(path: &Path) -> bool {
    path.extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("tga"))
}

pub(super) fn probe(path: &Path) -> bool {
    let mut head = [0; 32];
    let Ok(mut file) = crate::system::MediaFile::open(path) else {
        return false;
    };
    let n = file.read(&mut head).unwrap_or_default();
    detect(&head[..n], targa(path)).is_some()
}

fn brand(b: &[u8]) -> Option<Kind> {
    match b.get(8..12)? {
        b"heic" | b"heix" | b"hevc" | b"hevx" => Some(Kind::Heif),
        b"heim" | b"heis" => Some(Kind::Heif),
        b"mif1" | b"msf1" | b"mif2" | b"mif3" => Some(Kind::Heif),
        b"avif" | b"avis" => Some(Kind::Avif),
        _ => None,
    }
}

pub(crate) fn detect(b: &[u8], tga: bool) -> Option<Kind> {
    use Kind::*;
    match b.get(..4)? {
        b"RIFF" if b.get(8..12)? == b"WEBP" => Some(Webp),
        _ if b.get(4..8) == Some(b"ftyp") => brand(b),
        b"\x89PNG" => Some(Png),
        b"II*\0" | b"MM\0*" | b"II+\0" | b"MM\0+" => Some(Tiff),
        [255, 10, ..] => Some(Jxl),
        _ if b.starts_with(b"\0\0\0\x0cJXL \r\n\x87\n") => Some(Jxl),
        // The first four bytes alone also match an MPEG picture header.
        b"\0\0\x01\0" if raster::icon_header(b) => Some(Ico),
        _ => other_header(b, tga),
    }
}

fn other_header(b: &[u8], tga: bool) -> Option<Kind> {
    use Kind::*;
    match b.get(..4)? {
        [255, 216, 255, _] => Some(Jpeg),
        [b'B', b'M', ..] => Some(Bmp),
        b"GIF8" => Some(Gif),
        _ if raster::targa_header(b, tga) => Some(Tga),
        _ => None,
    }
}

pub(super) fn playback(path: &Path) -> Result<Media, String> {
    let bytes = Media::read_whole(path)?;
    detect(&bytes, targa(path))
        .and_then(|kind| open(kind, &bytes, true))
        .ok_or_else(|| format!("Invalid image: {}", path.display()))
}

pub(super) fn decode(kind: Kind, b: &[u8]) -> Option<Media> {
    open(kind, b, false)
}

fn open(kind: Kind, b: &[u8], playback: bool) -> Option<Media> {
    use Kind::*;
    index::active()?;
    let mut m = match kind {
        Webp | Heif | Avif | Png => series::decode(kind, b, playback),
        Jxl => xl::decode(b, playback),
        Ico | Tiff => pages::decode(kind, b, None, playback),
        Tga => raster::decode(kind, b),
        Gif => images::gif(b, playback),
        _ => legacy(kind, b, playback),
    }?;
    colors::apply(&mut m, b);
    Some(m)
}

fn legacy(kind: Kind, b: &[u8], playback: bool) -> Option<Media> {
    let mut m = Media::default();
    match kind {
        Kind::Jpeg => images::jpeg(&mut m, b, playback)?,
        Kind::Bmp => images::bmp(&mut m, b)?,
        _ => return None,
    }
    if m.photo.is_none() {
        m.push_photo(Photo {
            depth: 8,
            ..Default::default()
        });
    }
    Some(m)
}

/// Keep the complete sequence, including alpha and deep samples, within
/// the whole-file memory budget. Reject invalid geometry before decoding.
fn budget(w: u32, h: u32, depth: u8, count: usize) -> Option<()> {
    if !(1..=8192).contains(&w)
        || !(1..=8192).contains(&h)
        || !(1..=16).contains(&depth)
        || !(1..=100_000).contains(&count)
    {
        return None;
    }
    let stride = if depth > 8 { 12 } else { 4 };
    let frame = w as usize * h as usize * stride;
    (frame <= LIMIT / count).then_some(())
}

/// File details use the picture format even for RIFF and ISO containers.
pub(crate) fn name(header: &[u8], frames: usize) -> Option<&'static str> {
    Some(match detect(header, true)? {
        Kind::Webp => "WebP",
        Kind::Heif => "HEIC / HEIF",
        Kind::Avif => "AVIF",
        Kind::Png if frames > 1 => "APNG",
        Kind::Tiff => "TIFF",
        Kind::Jxl => "JPEG XL",
        Kind::Ico => "ICO",
        Kind::Tga => "TGA",
        // Keep the existing encoder details for ordinary PNG and JPEG.
        Kind::Png | Kind::Jpeg | Kind::Gif | Kind::Bmp => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_limit_includes_alpha_and_words() {
        assert!(budget(8192, 8192, 8, 2).is_some());
        assert!(budget(8192, 8192, 8, 3).is_none());
        assert!(budget(8192, 8192, 16, 1).is_none());
        assert!(budget(640, 480, 16, 150).is_none());
        assert!(budget(u32::MAX, 1, 8, usize::MAX).is_none());
        assert!(budget(0, 1, 8, 1).is_none());
        assert!(budget(1, 1, 8, 100_001).is_none());
    }

    #[test]
    fn similar_container_headers_are_not_photos() {
        for h in [
            b"RIFF....WAVE",
            b"RIFF....AVI ",
            b"....ftypisom",
            b"....ftypmp42",
            b"....ftypqt  ",
            b"\0\0\x01\0........",
        ] {
            assert_eq!(detect(h, false), None);
        }
    }
}
