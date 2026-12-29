// Colours and controls of the interface. Media textures, exported frames and
// subtitle colours do not go through this palette.
use super::*;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Look {
    #[default]
    Dark,
    Light,
}
#[derive(Clone, Copy)]
pub(super) struct Theme {
    pub window: Color,
    pub panel: Color,
    pub chrome: Color,
    pub button: Color,
    pub hover: Color,
    pub ink: Color,
    pub muted: Color,
    pub faint: Color,
    pub accent: Color,
    pub selection: Color,
    pub chip: Color,
    pub on_chip: Color,
    pub edge: Color,
    pub outline: Color,
    pub name: Color,
    pub warn: Color,
    /// Sound behind the line of the equalizer.
    pub level: Color,
    /// The chosen place of a switch: its edge, its plate and its words.
    pub lock: Color,
    pub lock_fill: Color,
    pub on_lock: Color,
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Icon {
    Previous,
    Play,
    Pause,
    Next,
    Stop,
    Shuffle,
    Repeat,
    Full,
    Volume,
    Muted,
    Split,
    Cinema,
    Compact,
    Queue,
    Details,
    Menu,
    Leave,
    Plus,
    Find,
    More,
    Cross,
    Down,
}
fn rgb(hex: u32) -> Color {
    Color::RGB((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}
fn mix(a: Color, b: Color, f: f32) -> Color {
    let blend = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * f).round() as u8;
    Color::RGB(blend(a.r, b.r), blend(a.g, b.g), blend(a.b, b.b))
}
impl Look {
    pub const ALL: [Self; 2] = [Self::Light, Self::Dark];
    pub fn name(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
    pub fn theme(self, custom: Option<usize>) -> Theme {
        let light = self == Self::Light;
        let c = |a, b| rgb(if light { a } else { b });
        let own = custom.and_then(|i| COLORS.get(i)).copied();
        let accent = match own {
            Some(v) if light => mix(v, Color::BLACK, 0.45),
            Some(v) => v,
            None => c(0x2a6dc9, 0x4a90d9),
        };
        let panel = c(0xffffff, 0x252526);
        let ink = c(0x1b1b1b, 0xd6d6d6);
        Theme {
            window: c(0xf0f0f0, 0x1f1f1f),
            panel,
            chrome: c(0xf5f5f5, 0x2b2b2b),
            button: c(0xf7f7f7, 0x333333),
            hover: c(0xe3e3e3, 0x3a3a3a),
            ink,
            muted: c(0x5f5f5f, 0x9a9a9a),
            faint: c(0xababab, 0x5e5e5e),
            accent,
            selection: match own {
                Some(_) => mix(panel, accent, 0.25),
                None => c(0xcce4f7, 0x094771),
            },
            chip: match own {
                Some(_) => mix(panel, accent, 0.15),
                None => c(0xe3eefa, 0x1d2b3a),
            },
            on_chip: match own {
                Some(_) => mix(accent, ink, 0.4),
                None => c(0x0c3b70, 0xb9d7f5),
            },
            edge: c(0xc9c9c9, 0x3c3c3c),
            outline: c(0x9a9a9a, 0x5a5a5a),
            name: c(0xa44a18, 0xe0a070),
            warn: c(0xb35c00, 0xe0a040),
            level: c(0xb2b2b2, 0x6a6a6a),
            lock: c(0xb35c00, 0xe0a040),
            lock_fill: c(0xfff3e0, 0x3a2f1a),
            on_lock: c(0x7a3e00, 0xffd18a),
        }
    }
}
/// Colours of controls that float over a picture.
pub(super) fn floating(custom: Option<usize>) -> Theme {
    Theme {
        chrome: rgb(0x1c1e22),
        ink: rgb(0xf2f2f2),
        muted: rgb(0xb4b8bf),
        edge: rgb(0x4a4e55),
        outline: rgb(0x70757e),
        hover: rgb(0x3d4148),
        ..Look::Dark.theme(custom)
    }
}
/// A plate that lets some of the picture through.
pub(super) fn glass(c: &mut WindowCanvas, r: Rect) {
    round(c, r, 6, Color::RGBA(20, 22, 26, 219))
}
pub(super) fn line(c: &mut WindowCanvas, a: (i32, i32), b: (i32, i32), color: Color) {
    c.set_draw_color(color);
    let _ = c.draw_line(a, b);
}
pub(super) fn frame(c: &mut WindowCanvas, r: Rect, color: Color) {
    c.set_draw_color(color);
    let _ = c.draw_rect(r);
}
pub(super) fn round(c: &mut WindowCanvas, r: Rect, radius: i32, color: Color) {
    let d = radius.min(r.width() as i32 / 2).min(r.height() as i32 / 2);
    for y in 0..r.height() as i32 {
        let from = d - y.min(r.height() as i32 - 1 - y);
        let inset = if from > 0 {
            let dy = from as f32 - 0.5;
            d - ((d * d) as f32 - dy * dy).max(0.).sqrt().round() as i32
        } else {
            0
        };
        line(
            c,
            (r.left() + inset, r.top() + y),
            (r.right() - 1 - inset, r.top() + y),
            color,
        );
    }
}
/// The mark of what is on. The place is its left end.
pub(super) fn tick(c: &mut WindowCanvas, x: i32, y: i32, color: Color) {
    for i in 0..3 {
        line(c, (x + i, y + i), (x + i, y + 1 + i), color)
    }
    for i in 0..6 {
        line(c, (x + 3 + i, y + 2 - i), (x + 3 + i, y + 3 - i), color)
    }
}
impl Theme {
    /// A bordered push button.
    pub fn button(self, c: &mut WindowCanvas, r: Rect, active: bool, hover: bool) {
        let (fill, border) = match (active, hover) {
            (true, _) => (self.chip, self.accent),
            (_, true) => (self.hover, self.outline),
            _ => (self.button, self.outline),
        };
        round(c, r, 2, border);
        let inner = Rect::new(r.x() + 1, r.y() + 1, r.width() - 2, r.height() - 2);
        round(c, inner, 1, fill)
    }
    /// A round mark on a track, for the position and the volume.
    pub fn thumb(self, c: &mut WindowCanvas, x: i32, y: i32, r: i32) {
        let disc = |c: &mut WindowCanvas, r: i32, color| {
            round(
                c,
                Rect::new(x - r, y - r, 2 * r as u32 + 1, 2 * r as u32 + 1),
                r,
                color,
            )
        };
        disc(c, r + 1, self.chrome);
        disc(c, r, self.accent)
    }
    pub fn icon(self, c: &mut WindowCanvas, icon: Icon, x: i32, y: i32, color: Color) {
        let triangle = |c: &mut WindowCanvas, x: i32, size: i32, dir: i32| {
            for j in -size..=size {
                let n = (size - j.abs()) * 3 / 2;
                line(c, (x, y + j), (x + n * dir, y + j), color)
            }
        };
        let block = |c: &mut WindowCanvas, dx: i32, dy: i32, w: u32, h: u32| {
            fill(c, Rect::new(x + dx, y + dy, w, h), color)
        };
        let outline = |c: &mut WindowCanvas, dx: i32, dy: i32, w: u32, h: u32| {
            frame(c, Rect::new(x + dx, y + dy, w, h), color)
        };
        match icon {
            Icon::Play => triangle(c, x - 5, 8, 1),
            Icon::Pause => {
                block(c, -6, -7, 4, 15);
                block(c, 3, -7, 4, 15)
            }
            Icon::Previous => {
                block(c, -6, -5, 2, 11);
                triangle(c, x + 6, 6, -1)
            }
            Icon::Next => {
                block(c, 5, -5, 2, 11);
                triangle(c, x - 6, 6, 1)
            }
            Icon::Stop => block(c, -5, -5, 11, 11),
            Icon::Shuffle => {
                for (a, b) in [(-4, 4), (4, -4)] {
                    line(c, (x - 8, y + a), (x - 4, y + a), color);
                    line(c, (x - 4, y + a), (x + 3, y + b), color);
                    line(c, (x + 3, y + b), (x + 8, y + b), color);
                    line(c, (x + 5, y + b - 3), (x + 8, y + b), color);
                    line(c, (x + 5, y + b + 3), (x + 8, y + b), color)
                }
            }
            Icon::Repeat => {
                line(c, (x - 7, y - 4), (x + 7, y - 4), color);
                line(c, (x + 4, y - 7), (x + 7, y - 4), color);
                line(c, (x + 4, y - 1), (x + 7, y - 4), color);
                line(c, (x - 7, y + 4), (x + 7, y + 4), color);
                line(c, (x - 4, y + 7), (x - 7, y + 4), color);
                line(c, (x - 4, y + 1), (x - 7, y + 4), color)
            }
            Icon::Full => {
                for (sx, sy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
                    line(c, (x + 7 * sx, y + 6 * sy), (x + 3 * sx, y + 6 * sy), color);
                    line(c, (x + 7 * sx, y + 6 * sy), (x + 7 * sx, y + 2 * sy), color)
                }
            }
            Icon::Volume | Icon::Muted => {
                block(c, -7, -2, 3, 5);
                for i in 0..5 {
                    line(c, (x - 4 + i, y - 2 - i), (x - 4 + i, y + 2 + i), color)
                }
                if icon == Icon::Muted {
                    line(c, (x + 3, y - 3), (x + 8, y + 3), color);
                    line(c, (x + 3, y + 3), (x + 8, y - 3), color)
                } else {
                    line(c, (x + 3, y - 2), (x + 3, y + 2), color);
                    line(c, (x + 6, y - 4), (x + 6, y + 4), color)
                }
            }
            Icon::Split => {
                outline(c, -7, -5, 15, 11);
                block(c, 2, -5, 5, 11)
            }
            Icon::Cinema => outline(c, -7, -5, 15, 11),
            Icon::Compact => {
                outline(c, -7, -5, 15, 11);
                block(c, -7, 0, 15, 5)
            }
            Icon::Menu => {
                for dy in [-5, 0, 5] {
                    block(c, -8, dy - 1, 16, 2)
                }
            }
            Icon::Leave => {
                for (sx, sy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
                    line(c, (x + 7 * sx, y + 3 * sy), (x + 3 * sx, y + 3 * sy), color);
                    line(c, (x + 3 * sx, y + 7 * sy), (x + 3 * sx, y + 3 * sy), color)
                }
            }
            Icon::Queue => {
                for dy in [-4, 0, 4] {
                    block(c, -7, dy - 1, 2, 2);
                    block(c, -3, dy - 1, 10, 2)
                }
            }
            Icon::Details => {
                outline(c, -6, -7, 13, 15);
                block(c, -1, -4, 2, 2);
                block(c, -1, 0, 2, 5)
            }
            Icon::Plus => {
                block(c, -6, -1, 12, 2);
                block(c, -1, -6, 2, 12)
            }
            Icon::More => {
                for dx in [-6, -1, 4] {
                    block(c, dx, -1, 3, 3)
                }
            }
            Icon::Find => {
                let ring = [
                    (-3, -6),
                    (0, -6),
                    (3, -3),
                    (3, 0),
                    (0, 3),
                    (-3, 3),
                    (-6, 0),
                    (-6, -3),
                ];
                for (i, a) in ring.iter().enumerate() {
                    let b = ring[(i + 1) % 8];
                    line(c, (x + a.0, y + a.1), (x + b.0, y + b.1), color)
                }
                line(c, (x + 2, y + 2), (x + 6, y + 6), color);
                line(c, (x + 3, y + 2), (x + 7, y + 6), color)
            }
            Icon::Cross => {
                line(c, (x - 3, y - 3), (x + 3, y + 3), color);
                line(c, (x - 3, y + 3), (x + 3, y - 3), color)
            }
            Icon::Down => {
                for y in [y - 2, y - 1] {
                    line(c, (x - 3, y), (x, y + 3), color);
                    line(c, (x, y + 3), (x + 3, y), color)
                }
            }
        }
    }
}
