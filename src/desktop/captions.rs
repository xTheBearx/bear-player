//! Draw text and bitmap caption tracks with user-selected styles and timing.

use super::*;
mod editor;
use editor::Appearance;
pub(super) use editor::{Edit, Field};

#[derive(Default)]
pub(super) struct Captions {
    pub second: Option<usize>,
    pub scale: f64,
    pub anchor: Option<(f64, f64)>,
    pub query: String,
    applied: Appearance,
    pub editor: editor::Editor,
    pub fonts: Vec<std::sync::Arc<Font>>,
}
const SIZES: [usize; 6] = [17, 21, 25, 29, 34, 40];
const ALPHA: [u8; 4] = [0, 102, 190, 255];
const POS: [&str; 3] = ["Automatic", "Top", "Bottom"];
pub(super) const COLORS: [(&str, Color); 5] = [
    ("Automatic", WHITE),
    ("White", Color::WHITE),
    ("Gold", GOLD),
    ("Cyan", Color::CYAN),
    ("Green", Color::GREEN),
];
impl Captions {
    pub fn reset(&mut self) {
        self.second = None;
        self.reset_timing();
        self.query.clear();
        self.applied.0[Field::Font as usize] = 0;
        self.begin_style();
        self.fonts.clear();
    }
    pub fn rate(&self) -> f64 {
        if self.scale > 0. { self.scale } else { 1. }
    }
    pub fn align(&mut self, cue: f64, position: f64, delay: &mut f64) -> String {
        if let Some((a, b)) = self.anchor {
            let ratio = (position - b) / (cue - a);
            if !ratio.is_finite() || !(0.25..=4.).contains(&ratio) {
                return "Choose a different cue and a matching playback time".into();
            }
            self.scale = ratio;
            *delay = b - a * ratio;
            self.anchor = None;
            format!("Caption timing · {:.4}× {:+.3} s", ratio, *delay)
        } else {
            self.anchor = Some((cue, position));
            self.scale = 1.;
            *delay = position - cue;
            "First sync point saved · choose the second at another playback time".into()
        }
    }
    pub fn reset_timing(&mut self) {
        self.scale = 1.;
        self.anchor = None;
    }
}
#[derive(Default)]
struct Style {
    color: Option<Color>,
    size: Option<f32>,
    align: usize,
    face: String,
    outline: Option<usize>,
    bold: bool,
}
fn dialogue(s: &str) -> (Style, String) {
    let mut style = Style::default();
    let mut text = String::new();
    let mut rest = s;
    while let Some((before, after)) = rest.split_once('{') {
        let Some((block, tail)) = after.split_once('}') else {
            break;
        };
        text.push_str(before);
        rest = tail;
        for tag in block.split('\\').skip(1) {
            if let Some(v) = tag.strip_prefix("an") {
                style.align = v.parse::<usize>().unwrap_or(0).min(9)
            } else if let Some(v) = tag.strip_prefix("fs") {
                style.size = v.parse::<f32>().ok().filter(|v| v.is_finite())
            } else if let Some(v) = tag.strip_prefix("fn") {
                style.face = v.into()
            } else if let Some(v) = tag.strip_prefix("bord") {
                style.outline = v.parse::<f32>().ok().map(|n| (n as usize).min(4))
            } else if let Some(v) = tag.strip_prefix("b") {
                style.bold = v == "1" || v == "-1"
            } else if let Some(v) = tag.strip_prefix("1c&H").or_else(|| tag.strip_prefix("c&H"))
                && let Ok(n) = u32::from_str_radix(v.trim_end_matches('&'), 16)
            {
                style.color = Some(Color::RGB(n as u8, (n >> 8) as u8, (n >> 16) as u8));
            }
        }
    }
    text.push_str(rest);
    (style, text.replace(r"\h", " ").replace(r"\n", "\n"))
}
pub fn plain(s: &str) -> String {
    dialogue(s).1
}
pub fn draw(p: &Player, c: &mut WindowCanvas, default: &Font, w: i32, full: i32, lift: i32) {
    // The part of the picture that no control covers.
    let h = full - lift;
    let cc = &p.ui.sub;
    let now = (p.pos - p.delay) / cc.rate();
    let mut rows = [0; 3];
    for secondary in [false, true] {
        let cues = if secondary {
            let Some(n) = cc.second.filter(|&n| n != p.ui.caption) else {
                continue;
            };
            let Some((_, cues)) = p.ui.captions.get(n) else {
                continue;
            };
            cues
        } else {
            &p.cues
        };
        let index = if secondary {
            cc.second.unwrap()
        } else {
            p.ui.caption
        };
        if let Some(frames) =
            p.ui.captions
                .get(index)
                .and_then(|(name, _)| p.ui.bitmaps.get(name))
        {
            bitmap_rows(c, frames, (w, full), lift, now);
            continue;
        }
        for (_, _, s) in cues
            .iter()
            .filter(|(a, b, _)| *a <= now && now < *b)
            .take(5)
        {
            draw_text(c, cc, default, (w, h), secondary, s, &mut rows);
        }
    }
}

fn bitmap_rows(
    c: &mut WindowCanvas,
    frames: &[bear_player::bitmap::Bitmap],
    (w, full): (i32, i32),
    lift: i32,
    now: f64,
) {
    let h = full - lift;
    for f in frames
        .iter()
        .filter(|f| f.start <= now && now < f.end)
        .take(64)
    {
        let creator = c.texture_creator();
        if let Ok(mut tex) =
            creator.create_texture_streaming(PixelFormatEnum::RGBA32, f.w as u32, f.h as u32)
        {
            tex.set_blend_mode(sdl2::render::BlendMode::BLEND);
            let scale = (w as f64 / f.canvas.0 as f64).min(full as f64 / f.canvas.1 as f64);
            let mut dest = Rect::new(
                (w - (f.canvas.0 as f64 * scale) as i32) / 2 + (f.x as f64 * scale) as i32,
                (full - (f.canvas.1 as f64 * scale) as i32) / 2 + (f.y as f64 * scale) as i32,
                ((f.w as f64 * scale) as u32).max(1),
                ((f.h as f64 * scale) as u32).max(1),
            );
            if lift > 0 && dest.bottom() > h && dest.top() > h / 2 {
                dest.set_bottom(h - 4)
            }
            if upload(&mut tex, &f.rgba(), f.w * 4).is_ok() {
                let _ = c.copy(&tex, None, zoom::area(dest));
            }
        }
    }
}

struct Text<'a> {
    font: &'a Font,
    size: f32,
    color: Color,
    alpha: u8,
    outline: i32,
    bold: bool,
}

impl Appearance {
    fn place(self, align: usize, secondary: bool) -> usize {
        let position = self.value(Field::Position);
        if secondary {
            return if position == 1 { 0 } else { 2 };
        }
        match position {
            1 => 2,
            2 => 0,
            _ => align.saturating_sub(1) / 3,
        }
    }

    fn face<'a>(self, cc: &'a Captions, st: &Style) -> Option<&'a Font> {
        let chosen = self.value(Field::Font);
        let explicit = chosen.checked_sub(1).and_then(|n| cc.fonts.get(n));
        let named = |name: &str| name.eq_ignore_ascii_case(&st.face);
        let auto = || {
            cc.fonts
                .iter()
                .find(|f| !st.face.is_empty() && f.name().is_some_and(named))
        };
        explicit.or_else(auto).map(|f| f.as_ref())
    }

    fn text<'a>(
        self,
        cc: &'a Captions,
        default: &'a Font,
        st: &Style,
        secondary: bool,
    ) -> Text<'a> {
        let size = SIZES[self.value(Field::Size)];
        let ink = self.value(Field::Color);
        let outline = self.value(Field::Outline);
        let automatic = if secondary { GOLD } else { WHITE };
        Text {
            font: self.face(cc, st).unwrap_or(default),
            size: match size {
                21 => st.size.unwrap_or(21.).clamp(10., 64.),
                _ => size as f32,
            },
            color: match ink {
                0 => st.color.unwrap_or(automatic),
                _ => COLORS[ink].1,
            },
            alpha: ALPHA[self.value(Field::Background)],
            outline: if outline == 0 {
                st.outline.unwrap_or(0) as i32
            } else {
                outline as i32
            },
            bold: st.bold,
        }
    }
}

impl Text<'_> {
    fn height(&self) -> i32 {
        (self.size * 1.45) as i32
    }

    fn left(area: Rect, width: i32, align: usize) -> i32 {
        let w = area.width() as i32;
        area.x()
            + match align {
                1 | 4 | 7 => 16,
                3 | 6 | 9 => w - width - 16,
                _ => (w - width) / 2,
            }
    }

    fn paint(&self, c: &mut WindowCanvas, s: &str, area: Rect, align: usize) {
        let w = area.width() as i32;
        let chars = s.chars().take(300);
        let width = zoom::width(self.font, chars, self.size).min(w - 30);
        if width <= 0 {
            return;
        }
        let x = Self::left(area, width, align);
        let y = area.y() + self.size as i32;
        if self.alpha > 0 {
            let span = (width + 12) as u32;
            let r = Rect::new(x - 6, area.y() - 3, span, area.height());
            fill(c, r, Color::RGBA(0, 0, 0, self.alpha));
        }
        let mut draw = |at, color| {
            label(c, self.font, s, at, self.size, color, width + 6);
        };
        let r = self.outline;
        if r > 0 {
            for (dx, dy) in [(-r, 0), (r, 0), (0, -r), (0, r)] {
                draw((x + dx, y + dy), Color::BLACK);
            }
        }
        if self.bold {
            draw((x + 1, y), self.color);
        }
        draw((x, y), self.color);
    }
}

fn draw_text(
    c: &mut WindowCanvas,
    cc: &Captions,
    default: &Font,
    (w, h): (i32, i32),
    secondary: bool,
    s: &str,
    rows: &mut [i32; 3],
) {
    let (st, txt) = dialogue(s);
    let style = cc.applied.text(cc, default, &st, secondary);
    let place = cc.applied.place(st.align, secondary);
    let lines = txt.lines().take(5).collect::<Vec<_>>();
    let line = style.height();
    let height = line * lines.len() as i32;
    let base = match place {
        0 => h - rows[0] - height - 8,
        1 => h / 2 + rows[1] - height / 2,
        _ => rows[2] + 6,
    };
    rows[place] += height;
    for (i, s) in lines.into_iter().enumerate() {
        let y = base + line * i as i32;
        let area = Rect::new(0, y, w.max(1) as u32, line as u32);
        style.paint(c, s, area, st.align);
    }
}

impl Captions {
    pub fn preview(&self, c: &mut WindowCanvas, default: &Font, area: Rect) {
        let draft = self.editor.draft;
        let mut text = draft.text(self, default, &Style::default(), false);
        text.size *= 0.6;
        let y = if draft.place(0, false) == 2 {
            area.y() + 8
        } else {
            area.bottom() - text.height() - 8
        };
        let line = Rect::new(area.x(), y, area.width(), text.height() as u32);
        let sample = "The last boat leaves at dusk.";
        let len = zoom::width(text.font, sample.chars(), text.size);
        let words = if len + 30 <= area.width() as i32 {
            sample
        } else {
            "Caption"
        };
        text.paint(c, words, line, 0);
    }
}

#[test]
fn dialogue_and_timing() {
    let (s, text) = dialogue(r"{\an8\fs24\c&H112233&}Hello");
    assert_eq!(text, "Hello");
    assert_eq!(s.align, 8);
    assert_eq!(s.color, Some(Color::RGB(51, 34, 17)));
    let mut cc = Captions::default();
    let mut delay = 0.;
    cc.align(10., 11., &mut delay);
    cc.align(110., 113., &mut delay);
    assert!((cc.rate() - 1.02).abs() < 1e-8);
    assert!((delay - 0.8).abs() < 1e-8);
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::exercise;
