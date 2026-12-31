//! Embedded desktop faces, glyph fallback, measurement and line fitting.

use super::*;
use desktop::zoom;
use std::{borrow::Cow, sync::OnceLock};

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

pub(crate) fn for_letter(f: &Font, ch: char) -> &Font {
    if f.has_glyph(ch) {
        return f;
    }
    FALLBACK
        .get()
        .and_then(|faces| faces.iter().find(|g| g.has_glyph(ch)))
        .unwrap_or(f)
}

struct Line<'a> {
    font: &'a Font,
    size: f32,
    width: i32,
}

impl Line<'_> {
    fn advance(&self, ch: char) -> i32 {
        let f = for_letter(self.font, ch);
        zoom::advance(&f.metrics(ch, self.size))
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

    fn elide(&self, text: &str) -> String {
        let file = MONO
            .get()
            .and_then(Option::as_ref)
            .is_some_and(|f| std::ptr::eq(self.font, f));
        let mut room = self.width - self.advance('…');
        if room < 0 {
            return String::new();
        }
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

pub(crate) fn label(
    c: &mut WindowCanvas,
    font: &Font,
    s: &str,
    (x, y): (i32, i32),
    size: f32,
    col: Color,
    width: i32,
) {
    // Draw a whole line in one SDL copy. Per-pixel SDL calls made even
    // a paused playlist expensive on software renderers.
    if width <= 0 || s.is_empty() {
        return;
    }
    // Everything from here on is counted in pixels.

    let (x, y, width, size) = (
        zoom::at(x),
        zoom::at(y),
        zoom::at(width),
        size * zoom::get(),
    );
    let height = (size * 1.6) as usize;
    let baseline = (size * 1.15) as i32;
    let mut rgba = vec![0u8; width as usize * height * 4];
    let mut pen = 0;
    let line = Line { font, size, width };
    for ch in line.fit(s).chars() {
        let letter = for_letter(font, ch).letter(ch, size);
        let (m, mask) = &*letter;
        if pen + m.width as i32 > width {
            break;
        }
        for (i, &a) in mask.iter().enumerate() {
            if a == 0 {
                continue;
            }
            let dx = pen + m.xmin + (i % m.width) as i32;
            let dy = baseline - m.ymin - m.height as i32 + (i / m.width) as i32;
            if (0..width).contains(&dx) && (0..height as i32).contains(&dy) {
                let at = ((dy * width + dx) as usize) * 4;
                rgba[at..at + 4].copy_from_slice(&[col.r, col.g, col.b, a])
            }
        }
        pen += zoom::advance(m);
    }
    let creator = c.texture_creator();
    if let Ok(mut tex) =
        creator.create_texture_streaming(PixelFormatEnum::RGBA32, width as u32, height as u32)
    {
        tex.set_blend_mode(sdl2::render::BlendMode::BLEND);
        if upload(&mut tex, &rgba, width as usize * 4).is_ok() {
            let _ = c.copy(
                &tex,
                None,
                Rect::new(x, y - baseline, width as u32, height as u32),
            );
        }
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
}
