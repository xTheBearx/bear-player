//! Keep repeated control labels on their own SDL renderer between frames.
use super::*;
use bear_player::font::Metrics;
use sdl2::video::WindowContext;
use std::{collections::VecDeque, sync::Arc};

const LABELS: usize = 192;
const PIXEL_BYTES: usize = 8 * 1024 * 1024;
const TEXT_BYTES: usize = 512;

pub(crate) trait Labels {
    fn label(&mut self, c: &mut WindowCanvas, text: &str, place: Place, style: Style);
}

// The space glyph is shared by calls on a single font. Keeping its Arc alive
// avoids confusing a different font at a reused address with this one.
// A glyph cache flush simply causes a miss.
type Face = Arc<(Metrics, Vec<u8>)>;

struct Entry<'a> {
    face: Face,
    fallback: bool,
    text: Box<str>,
    width: i32,
    size: f32,
    color: Color,
    bytes: usize,
    texture: Texture<'a>,
}

impl Entry<'_> {
    fn matches(&self, face: &Face, line: &Line, text: &str, color: Color) -> bool {
        self.width == line.width
            && self.size == line.size
            && self.color == color
            && self.text.as_ref() == text
            && self.fallback == FALLBACK.get().is_some()
            && Arc::ptr_eq(&self.face, face)
    }
}

pub(crate) struct LabelCache<'a, C = WindowContext> {
    creator: &'a TextureCreator<C>,
    entries: VecDeque<Entry<'a>>,
    bytes: usize,
}

impl<'a, C> LabelCache<'a, C> {
    pub(crate) fn new(creator: &'a TextureCreator<C>) -> Self {
        Self {
            creator,
            entries: VecDeque::new(),
            bytes: 0,
        }
    }

    fn texture(&mut self, line: &Line, text: &str, color: Color) -> Option<&Texture<'a>> {
        let bytes = line.width as usize * line.height() * 4;
        if text.len() > TEXT_BYTES || bytes > PIXEL_BYTES {
            return None;
        }
        let face = line.font.letter(' ', 1.);
        let same = |entry: &Entry| entry.matches(&face, line, text, color);
        if let Some(index) = self.entries.iter().rposition(same) {
            let hit = self.entries.remove(index)?;
            self.entries.push_back(hit);
        } else {
            let texture = line.texture(self.creator, text, color)?;
            while self.entries.len() >= LABELS || self.bytes + bytes > PIXEL_BYTES {
                self.bytes -= self.entries.pop_front()?.bytes;
            }
            self.entries.push_back(Entry {
                face,
                fallback: FALLBACK.get().is_some(),
                text: text.into(),
                width: line.width,
                size: line.size,
                color,
                bytes,
                texture,
            });
            self.bytes += bytes;
        }
        Some(&self.entries.back()?.texture)
    }
}

impl Labels for LabelCache<'_> {
    fn label(&mut self, c: &mut WindowCanvas, text: &str, place: Place, style: Style) {
        if place.1 <= 0 || text.is_empty() {
            return;
        }
        let (line, dest) = Line::pixels(place, style);
        if self.creator.raw() == c.raw()
            && let Some(tex) = self.texture(&line, text, style.2)
            && c.copy(tex, None, dest).is_ok()
        {
            return;
        }
        label(c, text, place, style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdl2::{render::SurfaceCanvas, surface::Surface};

    fn canvas() -> SurfaceCanvas<'static> {
        Surface::new(200, 64, PixelFormatEnum::RGBA32)
            .unwrap()
            .into_canvas()
            .unwrap()
    }

    #[test]
    fn moving_a_label_reuses_its_texture_and_preserves_the_pixels() {
        let mut c = canvas();
        let creator = c.texture_creator();
        let mut labels = LabelCache::new(&creator);
        let f = regular().unwrap();
        let style = (&f, 13., Color::WHITE);
        let mut draw = |x| {
            let (line, rect) = Line::pixels(((x, 20), 76), style);
            let texture = labels.texture(&line, "Play", style.2).unwrap();
            c.copy(texture, None, rect).unwrap();
            let pixels = c.read_pixels(rect, PixelFormatEnum::RGBA32).unwrap();
            assert!(pixels.iter().any(|&byte| byte != 0));
            (texture.raw(), pixels)
        };
        assert_eq!(draw(0), draw(100));
        assert_eq!(labels.entries.len(), 1);
    }

    #[test]
    fn font_zoom_width_color_and_content_cannot_reuse_an_old_label() {
        let c = canvas();
        let creator = c.texture_creator();
        let mut labels = LabelCache::new(&creator);
        let f = regular().unwrap();
        let mut add = |font: &Font, text: &str, width, color| {
            let (line, _) = Line::pixels(((8, 16), width), (font, 12., color));
            labels.texture(&line, text, color).unwrap();
        };
        add(&f, "Play", 80, Color::WHITE);
        add(bold(&f), "Play", 80, Color::WHITE);
        add(&f, "Play", 70, Color::WHITE);
        add(&f, "Play", 80, Color::BLACK);
        add(&f, "Stop", 80, Color::WHITE);
        zoom::with(1.25, || add(&f, "Play", 64, Color::WHITE));
        assert_eq!(labels.entries.len(), 6);
    }

    #[test]
    fn long_playlists_bound_names_texture_bytes_and_label_count() {
        let c = canvas();
        let creator = c.texture_creator();
        let mut labels = LabelCache::new(&creator);
        let f = regular().unwrap();
        let (mut line, _) = Line::pixels(((0, 16), 60), (&f, 10., Color::WHITE));
        let long = "a".repeat(TEXT_BYTES + 1);
        assert!(labels.texture(&line, &long, Color::WHITE).is_none());
        for n in 0..LABELS {
            labels.texture(&line, &n.to_string(), Color::WHITE).unwrap();
        }
        labels.texture(&line, "0", Color::WHITE).unwrap();
        labels.texture(&line, "next", Color::WHITE).unwrap();
        assert_eq!(labels.entries.len(), LABELS);
        assert_eq!(labels.entries[0].text.as_ref(), "2");

        line.width = 4096;
        line.size = 160.;
        for name in ["first", "second", "last"] {
            labels.texture(&line, name, Color::WHITE).unwrap();
        }
        assert_eq!(labels.bytes, PIXEL_BYTES);
        assert_eq!(labels.entries.len(), 2);
        line.width *= 3;
        assert!(labels.texture(&line, "too wide", Color::WHITE).is_none());
        assert_eq!(labels.bytes, PIXEL_BYTES);
    }
}
