//! Address native photo pixels using the upright preview's coordinates.

use super::{Kind, Media, colors, detect, index, series};
use std::path::Path;

pub(crate) type Rect = [usize; 4];
pub(crate) type Size = (usize, usize);

impl Media {
    /// Decode a native detail view using [left, top, width, height].
    pub fn playback_region(path: &Path, rect: Rect) -> Result<Self, String> {
        if !(1..=4096).contains(&rect[2]) || !(1..=4096).contains(&rect[3]) {
            return Err("Invalid detail view size".into());
        }
        let bytes = Self::read_whole(path)?;
        let mut media = detail(&bytes, rect).ok_or("Cannot open detail view")?;
        colors::apply(&mut media, &bytes);
        Ok(media)
    }
}

fn detail(b: &[u8], rect: Rect) -> Option<Media> {
    use Kind::*;
    index::active()?;
    let kind = detect(b, false)?;
    match kind {
        Jpeg => crate::jpeg::region(b, rect),
        Png | Tiff | Webp | Heif | Avif => series::region(kind, b, rect),
        _ => None,
    }
}

pub(crate) fn upright((w, h): Size, turn: usize) -> Size {
    if turn >= 5 { (h, w) } else { (w, h) }
}

/// Undo the EXIF transform, accounting for the rectangle's far edge
/// when reflecting a crop in either axis.
pub(crate) fn encoded(rect: Rect, (w, h): Size, turn: usize) -> Option<Rect> {
    let [mut x, mut y, a, b] = rect;
    let (a, b) = upright((a, b), turn);
    if turn >= 5 {
        std::mem::swap(&mut x, &mut y);
    }
    let right = w.checked_sub(x)?.checked_sub(a)?;
    let bottom = h.checked_sub(y)?.checked_sub(b)?;
    if matches!(turn, 2 | 3 | 7 | 8) {
        x = right;
    }
    if matches!(turn, 3 | 4 | 6 | 7) {
        y = bottom;
    }
    Some([x, y, a, b])
}
