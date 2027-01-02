//! Embedded desktop faces, glyph fallback, measurement and line fitting.

use crate::{desktop::zoom, texture::upload};
use bear_player::font::Font;
use sdl2::{
    pixels::{Color, PixelFormatEnum},
    rect::Rect,
    render::{Texture, TextureCreator, WindowCanvas},
};
use std::{borrow::Cow, fs, sync::OnceLock};

mod cache;
pub(crate) use cache::{LabelCache, Labels};

type Place = ((i32, i32), i32);
type Style<'f> = (&'f Font, f32, Color);

const BODY: &[u8] = include_bytes!("../data/fonts/Inter-400.ttf");
const EMPHASIS: &[u8] = include_bytes!("../data/fonts/Inter-600.ttf");
const STRONG: &[u8] = include_bytes!("../data/fonts/Inter-700.ttf");
const NAME: &[u8] = include_bytes!("../data/fonts/JetBrainsMonoNL-Regular.ttf");

static SEMIBOLD: OnceLock<Option<Font>> = OnceLock::new();
static BOLD: OnceLock<Option<Font>> = OnceLock::new();
static MONO: OnceLock<Option<Font>> = OnceLock::new();
static FALLBACK: OnceLock<Vec<Font>> = OnceLock::new();

pub(crate) fn regular() -> Result<Font, String> {
    Font::from_bytes(BODY.to_vec()).ok_or_else(|| "Cannot load Inter".into())
}

fn face<'f>(base: &'f Font, cache: &'static OnceLock<Option<Font>>, data: &[u8]) -> &'f Font {
    cache
        .get_or_init(|| Font::from_bytes(data.to_vec()))
        .as_ref()
        .unwrap_or(base)
}

pub(crate) fn semibold(f: &Font) -> &Font {
    face(f, &SEMIBOLD, EMPHASIS)
}

pub(crate) fn bold(f: &Font) -> &Font {
    face(f, &BOLD, STRONG)
}

pub(crate) fn mono(f: &Font) -> &Font {
    face(f, &MONO, NAME)
}

fn alternatives() -> Vec<Font> {
    let paths = [
        "C:/Windows/Fonts/segoeui.ttf",
        "C:/Windows/Fonts/seguisym.ttf",
        "C:/Windows/Fonts/msyh.ttc",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    ];
    std::env::var("BEAR_FONT")
        .into_iter()
        .chain(paths.map(String::from))
        .filter_map(|p| Font::from_bytes(fs::read(p).ok()?))
        .collect()
}

pub(crate) fn prepare() {
    FALLBACK.get_or_init(alternatives);
}

fn for_letter(f: &Font, ch: char) -> &Font {
    if f.has_glyph(ch) {
        return f;
    }
    FALLBACK
        .get()
        .and_then(|faces| faces.iter().find(|g| g.has_glyph(ch)))
        .unwrap_or(f)
}

/// How far a letter moves the pen, in pixels.
pub(crate) fn advance(m: &bear_player::font::Metrics) -> i32 {
    m.advance_width.round() as i32
}
/// Width of a text in units.
pub(crate) fn width(f: &Font, s: impl Iterator<Item = char>, size: f32) -> i32 {
    let pixels: i32 = s
        .map(|ch| advance(&for_letter(f, ch).metrics(ch, size * zoom::get())))
        .sum();
    (pixels as f32 / zoom::get()).ceil() as i32
}

struct Line<'a> {
    font: &'a Font,
    size: f32,
    width: i32,
}

impl<'f> Line<'f> {
    fn pixels(((x, y), width): Place, (font, size, _): Style<'f>) -> (Self, Rect) {
        let line = Self {
            font,
            size: size * zoom::get(),
            width: zoom::at(width),
        };
        let top = zoom::at(y) - line.baseline();
        let dest = Rect::new(zoom::at(x), top, line.width as u32, line.height() as u32);
        (line, dest)
    }

    fn baseline(&self) -> i32 {
        (self.size * 1.15) as i32
    }

    fn height(&self) -> usize {
        (self.size * 1.6) as usize
    }

    fn texture<'t, C>(
        &self,
        creator: &'t TextureCreator<C>,
        text: &str,
        color: Color,
    ) -> Option<Texture<'t>> {
        let mut mask = TextMask::new(self);
        mask.paint(self, text, color);
        let format = PixelFormatEnum::RGBA32;
        let mut tex = creator
            .create_texture_streaming(format, self.width as u32, self.height() as u32)
            .ok()?;
        tex.set_blend_mode(sdl2::render::BlendMode::BLEND);
        upload(&mut tex, &mask.rgba, self.width as usize * 4).ok()?;
        Some(tex)
    }

    fn advance(&self, ch: char) -> i32 {
        let f = for_letter(self.font, ch);
        advance(&f.metrics(ch, self.size))
    }

    fn fit<'s>(&self, text: &'s str) -> Cow<'s, str> {
        let mut left = self.width;
        for (i, ch) in text.chars().enumerate() {
            left -= self.advance(ch);
            if left < 0 || i == 300 {
                return Cow::Owned(self.elide(text));
            }
        }
        Cow::Borrowed(text)
    }

    fn suffix(&self, text: &str, mut room: i32) -> (usize, i32) {
        let file = MONO
            .get()
            .and_then(Option::as_ref)
            .is_some_and(|f| std::ptr::eq(self.font, f));
        let mut end = text.len();
        if file {
            let budget = room / 2;
            for (i, ch) in text.char_indices().rev().take(128) {
                let w = self.advance(ch);
                if room - w < budget {
                    break;
                }
                end = i;
                room -= w;
            }
        }
        (end, room)
    }
    fn elide(&self, text: &str) -> String {
        let room = self.width - self.advance('…');
        if room < 0 {
            return String::new();
        }
        let (end, mut room) = self.suffix(text, room);
        let mut start = 0;
        for (i, ch) in text[..end].char_indices().take(298) {
            room -= self.advance(ch);
            if room < 0 {
                break;
            }
            start = i + ch.len_utf8();
        }
        format!("{}…{}", &text[..start], &text[end..])
    }
}

struct TextMask {
    rgba: Vec<u8>,
    width: i32,
    height: usize,
    baseline: i32,
}
impl TextMask {
    fn new(line: &Line) -> Self {
        let width = line.width;
        let height = line.height();
        Self {
            width,
            height,
            baseline: line.baseline(),
            rgba: vec![0; width as usize * height * 4],
        }
    }
    fn glyph(&mut self, pen: i32, m: &bear_player::font::Metrics, mask: &[u8], col: Color) {
        let (width, height, baseline) = (self.width, self.height, self.baseline);
        for (i, &a) in mask.iter().enumerate() {
            if a == 0 {
                continue;
            }
            let dx = pen + m.xmin + (i % m.width) as i32;
            let dy = baseline - m.ymin - m.height as i32 + (i / m.width) as i32;
            if (0..width).contains(&dx) && (0..height as i32).contains(&dy) {
                let at = ((dy * width + dx) as usize) * 4;
                self.rgba[at..at + 4].copy_from_slice(&[col.r, col.g, col.b, a])
            }
        }
    }
    fn paint(&mut self, line: &Line, text: &str, col: Color) {
        let mut pen = 0;
        for ch in line.fit(text).chars() {
            let letter = for_letter(line.font, ch).letter(ch, line.size);
            let (m, mask) = &*letter;
            if pen + m.width as i32 > self.width {
                break;
            }
            self.glyph(pen, m, mask, col);
            pen += advance(m);
        }
    }
}

/// Draw transient text such as edit fields without retaining the contents.
pub(crate) fn label(c: &mut WindowCanvas, s: &str, place: Place, style: Style) {
    if place.1 <= 0 || s.is_empty() {
        return;
    }
    let (line, dest) = Line::pixels(place, style);
    if let Some(texture) = line.texture(&c.texture_creator(), s, style.2) {
        let _ = c.copy(&texture, None, dest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_faces_are_distinct_and_keep_operator_characters() {
        let f = regular().unwrap();
        let faces = [&f, semibold(&f), bold(&f), mono(&f)];
        for (i, font) in faces.iter().enumerate() {
            assert!(font.has_glyph('…'));
            assert!(faces[..i].iter().all(|old| !std::ptr::eq(*old, *font)));
        }
        let m = mono(&f);
        for ch in ['<', '=', 'i', 'W'] {
            assert!(m.has_glyph(ch));
            assert_eq!(
                m.metrics(ch, 12.).advance_width,
                m.metrics('0', 12.).advance_width
            );
        }
    }

    #[test]
    fn measured_units_fit_the_same_glyphs_at_fractional_zoom() {
        let font = regular().unwrap();
        let text = "Audio · Ω…";
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            zoom::with(scale, || {
                let units = width(&font, text.chars(), 13.);
                let line = Line {
                    font: &font,
                    size: 13. * scale,
                    width: zoom::at(units),
                };
                assert_eq!(line.fit(text), text);
                let pixels: i32 = text.chars().map(|ch| line.advance(ch)).sum();
                assert_eq!(units, (pixels as f32 / scale).ceil() as i32);
            });
        }
    }

    #[test]
    fn narrow_labels_and_utf8_names_preserve_the_ending() {
        let f = regular().unwrap();
        let name = format!("{}冰.mp4", "ω".repeat(400));
        for scale in [1., 2.] {
            let line = Line {
                font: mono(&f),
                size: 12. * scale,
                width: (120. * scale) as i32,
            };
            let shown = line.fit(&name);
            assert!(shown.contains('…') && shown.ends_with(".mp4"));
            let size: i32 = shown.chars().map(|ch| line.advance(ch)).sum();
            assert!(size <= line.width);
            assert_eq!(line.fit("short"), "short");
        }
    }

    #[test]
    fn overhanging_glyph_clips_coverage_to_the_line() {
        let mut line = TextMask {
            rgba: vec![0; 8],
            width: 2,
            height: 1,
            baseline: 1,
        };
        let m = bear_player::font::Metrics {
            xmin: -1,
            ymin: 0,
            width: 3,
            height: 1,
            advance_width: 2.,
        };
        line.glyph(0, &m, &[220, 0, 35], Color::RGB(4, 5, 6));
        assert_eq!(line.rgba, [0, 0, 0, 0, 4, 5, 6, 35]);
    }
}
