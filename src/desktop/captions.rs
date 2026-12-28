use super::*;
#[derive(Default)]
pub(super) struct Captions {
    pub second: Option<usize>,
    pub scale: f64,
    pub anchor: Option<(f64, f64)>,
    pub query: String,
    size: usize,
    color: usize,
    outline: usize,
    background: usize,
    position: usize,
    font: usize,
    pub fonts: Vec<std::sync::Arc<Font>>,
}
#[derive(Clone, Copy)]
pub enum Setting {
    Size,
    Color,
    Outline,
    Background,
    Position,
    Font,
    Reset,
}
const SIZES: [usize; 6] = [21, 25, 29, 34, 40, 17];
const POS: [&str; 3] = ["Automatic", "Top", "Bottom"];
const COLORS: [(&str, Color); 5] = [
    ("Automatic", WHITE),
    ("White", Color::WHITE),
    ("Gold", GOLD),
    ("Cyan", Color::CYAN),
    ("Green", Color::GREEN),
];
impl Captions {
    pub fn reset(&mut self) {
        self.second = None;
        self.anchor = None;
        self.scale = 1.;
        self.query.clear();
        self.font = 0;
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
    pub fn adjust(&mut self, a: Setting) {
        match a {
            Setting::Size => self.size = (self.size + 1) % SIZES.len(),
            Setting::Color => self.color = (self.color + 1) % COLORS.len(),
            Setting::Outline => self.outline = (self.outline + 1) % 4,
            Setting::Background => self.background = (self.background + 1) % 4,
            Setting::Position => self.position = (self.position + 1) % 3,
            Setting::Font => self.font = (self.font + 1) % (self.fonts.len() + 1),
            Setting::Reset => {
                self.scale = 1.;
                self.anchor = None;
            }
        }
    }
    pub fn settings(&self) -> [(String, Setting); 7] {
        [
            (format!("Size    {}", SIZES[self.size]), Setting::Size),
            (format!("Color    {}", COLORS[self.color].0), Setting::Color),
            (format!("Outline    {} px", self.outline), Setting::Outline),
            (
                format!("Background    {}%", [75, 100, 0, 40][self.background]),
                Setting::Background,
            ),
            (
                format!("Position    {}", POS[self.position]),
                Setting::Position,
            ),
            (
                format!(
                    "Font    {}",
                    self.font
                        .checked_sub(1)
                        .and_then(|i| self.fonts.get(i))
                        .and_then(|f| f.name())
                        .unwrap_or("Automatic")
                ),
                Setting::Font,
            ),
            ("Reset timing".into(), Setting::Reset),
        ]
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
            for f in frames
                .iter()
                .filter(|f| f.start <= now && now < f.end)
                .take(64)
            {
                let creator = c.texture_creator();
                if let Ok(mut tex) = creator.create_texture_streaming(
                    PixelFormatEnum::RGBA32,
                    f.w as u32,
                    f.h as u32,
                ) {
                    tex.set_blend_mode(sdl2::render::BlendMode::Blend);
                    let scale = (w as f64 / f.canvas.0 as f64).min(full as f64 / f.canvas.1 as f64);
                    let mut dest = Rect::new(
                        (w - (f.canvas.0 as f64 * scale) as i32) / 2 + (f.x as f64 * scale) as i32,
                        (full - (f.canvas.1 as f64 * scale) as i32) / 2
                            + (f.y as f64 * scale) as i32,
                        ((f.w as f64 * scale) as u32).max(1),
                        ((f.h as f64 * scale) as u32).max(1),
                    );
                    if lift > 0 && dest.bottom() > h && dest.top() > h / 2 {
                        dest.set_bottom(h - 4)
                    }
                    if tex.update(None, &f.rgba(), f.w * 4).is_ok() {
                        let _ = c.copy(&tex, None, dest);
                    }
                }
            }
            continue;
        }
        for (_, _, s) in cues
            .iter()
            .filter(|(a, b, _)| *a <= now && now < *b)
            .take(5)
        {
            let (st, txt) = dialogue(s);
            let font = cc
                .font
                .checked_sub(1)
                .and_then(|n| cc.fonts.get(n))
                .or_else(|| {
                    cc.fonts.iter().find(|f| {
                        !st.face.is_empty()
                            && f.name()
                                .is_some_and(|name| name.eq_ignore_ascii_case(&st.face))
                    })
                })
                .map(|f| f.as_ref())
                .unwrap_or(default);
            let size = (if cc.size == 0 {
                st.size.unwrap_or(21.)
            } else {
                SIZES[cc.size] as f32
            })
            .clamp(10., 64.);
            let color = if cc.color == 0 {
                st.color.unwrap_or(if secondary { GOLD } else { WHITE })
            } else {
                COLORS[cc.color].1
            };
            let line = (size * 1.45) as i32;
            let place = if secondary {
                if cc.position == 1 { 0 } else { 2 }
            } else {
                match cc.position {
                    1 => 2,
                    2 => 0,
                    _ => st.align.saturating_sub(1) / 3,
                }
            };
            let lines = txt.lines().take(5).collect::<Vec<_>>();
            let base = match place {
                0 => h - rows[0] - line * lines.len() as i32 - 8,
                1 => h / 2 + rows[1] - line * lines.len() as i32 / 2,
                _ => rows[2] + 6,
            };
            rows[place] += line * lines.len() as i32;
            for (i, s) in lines.into_iter().enumerate() {
                let y = base + line * i as i32 + size as i32;
                let width = s
                    .chars()
                    .take(300)
                    .map(|ch| font.metrics(ch, size).advance_width.round() as i32)
                    .sum::<i32>()
                    .min(w - 30);
                if width <= 0 {
                    continue;
                }
                let x = match st.align {
                    1 | 4 | 7 => 16,
                    3 | 6 | 9 => w - width - 16,
                    _ => (w - width) / 2,
                };
                let alpha = [190, 255, 0, 102][cc.background];
                if alpha > 0 {
                    fill(
                        c,
                        Rect::new(x - 6, y - size as i32 - 3, (width + 12) as u32, line as u32),
                        Color::RGBA(0, 0, 0, alpha),
                    );
                }
                let r = if cc.outline == 0 {
                    st.outline.unwrap_or(0)
                } else {
                    cc.outline
                } as i32;
                if r > 0 {
                    for (dx, dy) in [(-r, 0), (r, 0), (0, -r), (0, r)] {
                        label(c, font, s, x + dx, y + dy, size, Color::BLACK, width + 6);
                    }
                }
                if st.bold {
                    label(c, font, s, x + 1, y, size, color, width + 6);
                }
                label(c, font, s, x, y, size, color, width + 6);
            }
        }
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
