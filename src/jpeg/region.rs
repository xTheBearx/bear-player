//! Store only the JPEG coding units needed for a native-resolution crop.

use super::{Component, Decoder, Frame, Media};
use crate::photos::region::{Rect, Size, encoded, upright};
use crate::{images, photos::Photo};

#[derive(Clone, Copy)]
pub(super) struct Window {
    blocks: Rect,
    pub(super) size: Size,
    source: Size,
    trim: Rect,
}

impl Window {
    pub(super) fn new(f: &Frame, turn: usize, rect: Rect) -> Option<Self> {
        let source = upright((f.w, f.h), turn);
        let [x, y, w, h] = encoded(rect, (f.w, f.h), turn)?;
        let (u, v) = (8 * f.x, 8 * f.y);
        let (left, top) = (x / u, y / v);
        let cols = (x + w).div_ceil(u) - left;
        let rows = (y + h).div_ceil(v) - top;
        let (x0, y0) = (left * u, top * v);
        let size = ((f.w - x0).min(cols * u), (f.h - y0).min(rows * v));
        let reverse = match turn {
            6 => 8,
            8 => 6,
            _ => turn,
        };
        let local = [x - x0, y - y0, w, h];
        let trim = encoded(local, upright(size, turn), reverse)?;
        Some(Self {
            blocks: [left, top, cols, rows],
            size,
            source,
            trim,
        })
    }
}

impl Component {
    pub(super) fn tile(&mut self, area: Option<Window>, rows: usize) -> usize {
        let Some(window) = area else {
            self.pitch = self.row;
            return self.row * rows;
        };
        let [x, y, w, h] = window.blocks;
        self.pitch = w * self.x;
        self.offset = (x * self.x, y * self.y);
        self.pitch * h * self.y
    }

    /// Input offsets always refer to the entire scan. Rebase only when
    /// writing decoded samples. Progressive coefficients stay in scan order.
    pub(super) fn place(&self, at: usize, bytes: usize) -> Option<Size> {
        let x = (at % self.row).checked_sub(self.offset.0)?;
        let y = (at / self.row).checked_sub(self.offset.1)?;
        let stride = 8 * self.pitch * bytes;
        let start = y * 8 * stride + x * 8 * bytes;
        let inside = x < self.pitch && start < self.samples.len();
        inside.then_some((start, stride))
    }
}

pub(crate) fn region(b: &[u8], rect: Rect) -> Option<Media> {
    let mut decoder = Decoder::new();
    decoder.target = super::Target::Region(rect);
    let (mut frame, _) = decoder.image(b, 0)?;
    let window = frame.window?;
    frame.finish();
    let mut m = Media::default();
    images::show_jpeg(&mut m, frame.picture(&decoder))?;
    let [_, _, w, h] = window.trim;
    let rgb = m.frames.first_mut()?;
    trim(rgb, window.trim, (m.w, 3))?;
    let photo = m.photo.get_or_insert_with(|| Photo {
        depth: 8,
        ..Default::default()
    });
    if photo.depth > 8 {
        let mut words = photo.rgba16.to_vec();
        trim(&mut words, window.trim, (m.w, 4))?;
        photo.rgba16 = words.into();
    }
    m.dimensions(w, h, 0.2)?;
    m.photos.source = Some(window.source);
    Some(m)
}

fn trim<T: Copy>(data: &mut Vec<T>, rect: Rect, layout: Size) -> Option<()> {
    let (cols, channels) = layout;
    let [x, y, w, h] = rect;
    let len = w * channels;
    for row in 0..h {
        let start = ((y + row) * cols + x) * channels;
        if start + len > data.len() {
            return None;
        }
        data.copy_within(start..start + len, row * len);
    }
    data.truncate(len * h);
    Some(())
}
