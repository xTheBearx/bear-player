//! Browse TIFF directories and icon entries without decoding every page.

use super::{Kind, Media, colors, detect, index, raster, series};
use crate::{binary::le, binary::short};
use std::{collections::BTreeSet, path::Path};

impl Media {
    /// Select a TIFF page or icon size in file order (zero based).
    pub fn playback_page(path: &Path, page: usize) -> Result<Self, String> {
        let b = Self::read_whole(path)?;
        let mut media = detect(&b, false)
            .and_then(|kind| decode(kind, &b, Some(page), true))
            .ok_or("Invalid image or page number")?;
        colors::apply(&mut media, &b);
        Ok(media)
    }
}

pub(super) fn decode(
    kind: Kind,
    bytes: &[u8],
    page: Option<usize>,
    playback: bool,
) -> Option<Media> {
    index::active()?;
    let (mut media, current, count) = match kind {
        Kind::Tiff => tiff(bytes, page.unwrap_or(0), playback)?,
        Kind::Ico => icon(bytes, page)?,
        _ => return None,
    };
    media.photos.pages = Some((current, count));
    Some(media)
}

fn icon(b: &[u8], page: Option<usize>) -> Option<(Media, usize, usize)> {
    let count = short(b, 4)?;
    let items = b.get(6..6 + 16 * count)?.as_chunks::<16>().0;
    let current = page.or_else(|| {
        // Prefer resolution, then bit depth. Zero encodes 256 pixels.
        let side = |v: u8| if v == 0 { 256 } else { u32::from(v) };
        let rank = |(_, item): &(_, &[u8; 16])| {
            let area = side(item[0]) * side(item[1]);
            (area, short(*item, 6))
        };
        items.iter().enumerate().max_by_key(rank).map(|x| x.0)
    })?;
    let item = items.get(current)?;
    let (len, start) = (le(item, 8)?, le(item, 12)?);
    if len == 0 || start < 6 + 16 * count {
        return None;
    }
    let data = b.get(start..start.checked_add(len)?)?;
    let mut one = Vec::with_capacity(22 + len);
    one.extend([0, 0, 1, 0, 1, 0]);
    one.extend(&item[..12]);
    one.extend(22u32.to_le_bytes());
    one.extend(data);
    Some((raster::decode(Kind::Ico, &one)?, current, count))
}

type Selection = (Media, usize, usize);

fn tiff(bytes: &[u8], page: usize, playback: bool) -> Option<Selection> {
    let offsets = directories(bytes)?;
    let offset = offsets.get(page)?.clone();
    // TIFF offsets, including strip/tile locations, are absolute. Change
    // only the first directory pointer in a private copy of the header.
    let mut selected;
    let data = if page == 0 {
        bytes
    } else {
        selected = bytes.to_vec();
        selected.copy_within(offset, offsets[0].start);
        &selected
    };
    let media = series::decode(Kind::Tiff, data, playback)?;
    Some((media, page, offsets.len()))
}

fn reader(b: &[u8]) -> Option<impl Fn(usize, usize) -> Option<usize> + '_> {
    let big = b.get(..2)? == b"MM";
    Some(move |at: usize, n: usize| {
        let raw = b.get(at..at.checked_add(n)?)?;
        let mut v = [0; 8];
        if big {
            v[8 - n..].copy_from_slice(raw);
            v.reverse();
        } else {
            v[..n].copy_from_slice(raw);
        }
        usize::try_from(u64::from_le_bytes(v)).ok()
    })
}

fn directories(b: &[u8]) -> Option<Vec<std::ops::Range<usize>>> {
    let number = reader(b)?;
    let (ptr, count, entry) = match number(2, 2)? {
        42 => (4, 2, 12),
        43 if number(4, 2)? == 8 && number(6, 2)? == 0 => (8, 8, 20),
        _ => return None,
    };
    let mut seen = BTreeSet::new();
    let mut offsets = Vec::new();
    let mut at = ptr;
    loop {
        let directory = number(at, ptr)?;
        if directory == 0 {
            return Some(offsets);
        }
        let repeated = !seen.insert(directory);
        if directory < 2 * ptr || offsets.len() >= 4096 || repeated {
            return None;
        }
        offsets.push(at..at + ptr);
        let size = number(directory, count)?.checked_mul(entry)?;
        at = directory.checked_add(count)?.checked_add(size)?;
    }
}
