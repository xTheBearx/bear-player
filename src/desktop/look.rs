// Colours and controls of the interface. Media textures, exported frames and
// subtitle colours do not go through this palette.
use super::*;
mod icons;
mod system;
#[cfg(any(windows, test))]
mod title_bar;
pub(super) mod tokens;
#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "the registry and the window frame are reached through C functions"
)]
mod windows;
pub(super) use system::{observe, reduced_motion};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Look {
    #[default]
    Dark,
    Light,
    Contrast,
    System,
}
#[derive(Clone, Copy)]
pub(super) struct Theme {
    pub window: Color,
    pub panel: Color,
    pub chrome: Color,
    pub button: Color,
    pub button_hover: Color,
    pub down: Color,
    pub hover: Color,
    pub ink: Color,
    pub muted: Color,
    pub faint: Color,
    pub accent: Color,
    pub selection: Color,
    pub on_selection: Color,
    pub chip: Color,
    pub on_chip: Color,
    pub edge: Color,
    pub outline: Color,
    pub name: Color,
    pub warn: Color,
    pub on_state: Color,
    pub pass: Color,
    pub fail: Color,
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
use std::cell::Cell;
thread_local! {
    static HELD: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

pub(super) fn pointer(event: &sdl2::event::Event) {
    use sdl2::{
        event::{Event, WindowEvent},
        mouse::MouseButton,
    };
    match *event {
        Event::MouseButtonDown {
            mouse_btn: MouseButton::Left,
            x,
            y,
            ..
        } => {
            HELD.set(Some((x, y)));
        }
        Event::MouseButtonUp { .. }
        | Event::Window {
            win_event: WindowEvent::FocusLost,
            ..
        } => HELD.set(None),
        _ => (),
    }
}

pub(super) fn pressed(r: Rect) -> bool {
    HELD.get().is_some_and(|point| r.contains_point(point))
}

fn rgb(hex: u32) -> Color {
    Color::RGB((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}
fn mix(a: Color, b: Color, f: f32) -> Color {
    let blend = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * f).round() as u8;
    Color::RGB(blend(a.r, b.r), blend(a.g, b.g), blend(a.b, b.b))
}
impl Look {
    pub const ALL: [Self; 4] = {
        use Look::*;
        [Light, Dark, Contrast, System]
    };
    pub fn name(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Contrast => "High contrast",
            Self::Dark => "Dark",
            Self::System => "Follow system theme",
        }
    }
    pub fn theme(self, custom: Option<usize>) -> Theme {
        self.palette(custom, system::light())
    }

    fn is_light(self, system_light: bool) -> bool {
        match self {
            Self::Dark | Self::Contrast => false,
            Self::System => system_light,
            Self::Light => true,
        }
    }

    fn palette(self, custom: Option<usize>, system_light: bool) -> Theme {
        if self == Self::Contrast {
            return contrast();
        }
        let light = self.is_light(system_light);
        let base = if light { *tokens::LIGHT } else { *tokens::DARK };
        base.custom(custom, light)
    }
}

impl Theme {
    fn custom(self, custom: Option<usize>, light: bool) -> Theme {
        let Some(&color) = custom.and_then(|i| COLORS.get(i)) else {
            return self;
        };
        let accent = if light {
            mix(color, Color::BLACK, 0.45)
        } else {
            color
        };
        Theme {
            accent,
            selection: mix(self.panel, accent, 0.25),
            chip: mix(self.panel, accent, 0.15),
            on_chip: mix(accent, self.ink, 0.4),
            ..self
        }
    }

    pub fn selected(self) -> Self {
        let ink = self.on_selection;
        Self {
            ink,
            muted: ink,
            accent: ink,
            name: ink,
            ..self
        }
    }
}

pub(super) fn floating(custom: Option<usize>) -> Theme {
    tokens::OVERLAY.custom(custom, false)
}

pub(super) fn focus(c: &mut WindowCanvas, r: Rect, color: Color) {
    for inset in 0..tokens::FOCUS {
        if r.width().min(r.height()) > 2 * inset as u32 {
            let w = r.width() - 2 * inset as u32;
            let h = r.height() - 2 * inset as u32;
            frame(c, Rect::new(r.x() + inset, r.y() + inset, w, h), color);
        }
    }
}

/// A plate that lets some of the picture through.
pub(super) fn glass(c: &mut WindowCanvas, r: Rect) {
    round(c, r, tokens::GLASS_RADIUS, tokens::GLASS)
}
pub(super) fn line(c: &mut WindowCanvas, a: (i32, i32), b: (i32, i32), color: Color) {
    let z = zoom::get();
    if z == 1. {
        c.set_draw_color(color);
        let _ = c.draw_line(a, b);
        return;
    }
    let (dx, dy) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
    if dx == 0 || dy == 0 {
        let (x, y) = (a.0.min(b.0), a.1.min(b.1));
        return fill(c, Rect::new(x, y, dx as u32 + 1, dy as u32 + 1), color);
    }
    let dots = diagonal_dots(a, b, dx >= dy, z);
    c.set_draw_color(color);
    let _ = c.fill_rects(&dots);
}
fn diagonal_dots(a: (i32, i32), b: (i32, i32), across: bool, z: f32) -> Vec<Rect> {
    // Along its longer side a leaning line looks thinner than it is.
    let turn = |p: (i32, i32)| if across { p } else { (p.1, p.0) };
    let (a, b) = (turn(a), turn(b));
    let (a, b) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    let slope = (b.1 - a.1) as f32 / (b.0 - a.0) as f32;
    let width = (z * tokens::ICON_LINE).round() as u32;
    (zoom::at(a.0)..zoom::at(b.0 + 1))
        .map(|along| {
            let from = (along as f32 + 0.5) / z - 0.5 - a.0 as f32;
            let middle = (a.1 as f32 + 0.5 + slope * from) * z;
            let start = (middle - width as f32 / 2.).round() as i32;
            if across {
                Rect::new(along, start, 1, width)
            } else {
                Rect::new(start, along, width, 1)
            }
        })
        .collect()
}
pub(super) fn frame(c: &mut WindowCanvas, r: Rect, color: Color) {
    c.set_draw_color(color);
    let (r, t) = (zoom::area(r), zoom::thick(1));
    if t == 1 || r.width() <= 2 * t || r.height() <= 2 * t {
        let _ = c.draw_rect(r);
        return;
    }
    let (right, bottom) = (r.right() - t as i32, r.bottom() - t as i32);
    let inner = r.height() - 2 * t;
    let _ = c.fill_rects(&[
        Rect::new(r.x(), r.y(), r.width(), t),
        Rect::new(r.x(), bottom, r.width(), t),
        Rect::new(r.x(), r.y() + t as i32, t, inner),
        Rect::new(right, r.y() + t as i32, t, inner),
    ]);
}
pub(super) fn round(c: &mut WindowCanvas, r: Rect, radius: i32, color: Color) {
    let r = zoom::area(r);
    let d = zoom::at(radius)
        .min(r.width() as i32 / 2)
        .min(r.height() as i32 / 2);
    c.set_draw_color(color);
    for y in 0..r.height() as i32 {
        let from = d - y.min(r.height() as i32 - 1 - y);
        let inset = if from > 0 {
            let dy = from as f32 - 0.5;
            d - ((d * d) as f32 - dy * dy).max(0.).sqrt().round() as i32
        } else {
            0
        };
        let _ = c.draw_line(
            (r.left() + inset, r.top() + y),
            (r.right() - 1 - inset, r.top() + y),
        );
    }
}
/// The mark of what is on. The place is its left end.
pub(super) fn tick(c: &mut WindowCanvas, x: i32, y: i32, color: Color) {
    for y in [y, y + 1] {
        line(c, (x, y), (x + 2, y + 2), color);
        line(c, (x + 3, y + 2), (x + 8, y - 3), color)
    }
}
impl Theme {
    /// A bordered push button.
    pub fn button(self, c: &mut WindowCanvas, r: Rect, active: bool, hover: bool) {
        let (fill, border) = match (active, hover) {
            (_, true) if pressed(r) => (self.down, self.outline),
            (true, _) => (self.chip, self.accent),
            (_, true) => (self.button_hover, self.outline),
            _ => (self.button, self.outline),
        };
        round(c, r, tokens::CONTROL_RADIUS, border);
        let inner = Rect::new(r.x() + 1, r.y() + 1, r.width() - 2, r.height() - 2);
        round(c, inner, 1, fill)
    }
    /// A round mark on a track, for the position and the volume.
    pub fn thumb(self, c: &mut WindowCanvas, x: i32, y: i32, r: i32) {
        let disc = |c: &mut WindowCanvas, r: i32, color| {
            round(
                c,
                Rect::new(x - r, y - r, 2 * r as u32 + 1, 2 * r as u32 + 1),
                r + 1,
                color,
            )
        };
        disc(c, r + 1, self.chrome);
        disc(c, r, self.accent)
    }
}

const CYAN: Color = Color::RGB(85, 255, 255);
const GOLD_INK: Color = Color::RGB(255, 229, 102);
fn contrast() -> Theme {
    Theme {
        window: Color::BLACK,
        panel: Color::BLACK,
        chrome: Color::BLACK,
        button: Color::BLACK,
        button_hover: rgb(0x393939),
        down: rgb(0x505050),
        on_selection: Color::WHITE,
        on_state: Color::BLACK,
        pass: CYAN,
        fail: GOLD_INK,
        hover: rgb(0x393939),
        ink: Color::WHITE,
        muted: Color::WHITE,
        faint: rgb(0xbfbfbf),
        accent: CYAN,
        selection: rgb(0x143f73),
        chip: rgb(0x143f73),
        on_chip: Color::WHITE,
        edge: Color::WHITE,
        outline: Color::WHITE,
        name: GOLD_INK,
        warn: GOLD_INK,
        level: CYAN,
        lock: GOLD_INK,
        lock_fill: Color::BLACK,
        on_lock: GOLD_INK,
    }
}

#[test]
fn pressed_state_stays_in_the_original_button_until_focus_is_lost() {
    use sdl2::{
        event::{Event, WindowEvent},
        mouse::MouseButton,
    };
    let button = Rect::new(15, 20, 60, 28);
    pointer(&Event::MouseButtonDown {
        timestamp: 0,
        window_id: 1,
        which: 0,
        mouse_btn: MouseButton::Left,
        clicks: 1,
        x: 25,
        y: 26,
    });
    assert!(pressed(button));
    assert!(!pressed(Rect::new(150, 20, 60, 28)));
    pointer(&Event::Window {
        timestamp: 0,
        window_id: 1,
        win_event: WindowEvent::FocusLost,
    });
    assert!(!pressed(button));
}
