// Colours and controls of the interface. Media textures, exported frames and
// subtitle colours do not go through this palette.
use super::*;
mod system;
pub(super) mod tokens;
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
thread_local! {
    static HELD: std::cell::Cell<Option<(i32, i32)>> = const { std::cell::Cell::new(None) };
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
    pub const ALL: [Self; 4] = [Self::Light, Self::Dark, Self::Contrast, Self::System];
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

    fn palette(self, custom: Option<usize>, system_light: bool) -> Theme {
        let light = match self {
            Self::Contrast => return contrast(),
            Self::System => system_light,
            _ => self == Self::Light,
        };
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
    // Along its longer side a leaning line looks thinner than it is.
    let across = dx >= dy;
    let turn = |p: (i32, i32)| if across { p } else { (p.1, p.0) };
    let (a, b) = (turn(a), turn(b));
    let (a, b) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    let slope = (b.1 - a.1) as f32 / (b.0 - a.0) as f32;
    let width = (z * tokens::ICON_LINE).round() as u32;
    let dots: Vec<_> = (zoom::at(a.0)..zoom::at(b.0 + 1))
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
        .collect();
    c.set_draw_color(color);
    let _ = c.fill_rects(&dots);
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
    pub fn icon(self, c: &mut WindowCanvas, icon: Icon, x: i32, y: i32, color: Color) {
        let block = |c: &mut WindowCanvas, dx: i32, dy: i32, w: u32, h: u32| {
            fill(c, Rect::new(x + dx, y + dy, w, h), color)
        };
        let outline = |c: &mut WindowCanvas, dx: i32, dy: i32, w: u32, h: u32| {
            frame(c, Rect::new(x + dx, y + dy, w, h), color)
        };
        match icon {
            Icon::Play
            | Icon::Pause
            | Icon::Previous
            | Icon::Next
            | Icon::Stop
            | Icon::Shuffle
            | Icon::Repeat => transport_icon(c, icon, (x, y), color),
            Icon::Volume | Icon::Muted => volume_icon(c, icon, (x, y), color),
            Icon::Full | Icon::Leave => corners(c, icon, (x, y), color),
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
            Icon::Find => find_icon(c, (x, y), color),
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

fn find_icon(c: &mut WindowCanvas, (x, y): (i32, i32), color: Color) {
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
fn volume_icon(c: &mut WindowCanvas, icon: Icon, (x, y): (i32, i32), color: Color) {
    fill(c, Rect::new(x - 7, y - 2, 3, 5), color);
    let z = zoom::get();
    let (left, right) = (zoom::at(x - 4), zoom::at(x + 1));
    for column in left..right {
        let part = (column - left) as f32 / z;
        let high = ((2. + part + 0.5) * z) as i32;
        let middle = zoom::at(y) + (z / 2.) as i32;
        let top = if z == 1. { y - high } else { middle - high };
        let height = 2 * high as u32 + (z == 1.) as u32;
        c.set_draw_color(color);
        let _ = c.fill_rect(Rect::new(column, top, 1, height));
    }
    if icon == Icon::Muted {
        line(c, (x + 3, y - 3), (x + 8, y + 3), color);
        line(c, (x + 3, y + 3), (x + 8, y - 3), color)
    } else {
        line(c, (x + 3, y - 2), (x + 3, y + 2), color);
        line(c, (x + 6, y - 4), (x + 6, y + 4), color)
    }
}
fn transport_icon(c: &mut WindowCanvas, icon: Icon, (x, y): (i32, i32), color: Color) {
    let triangle = |c: &mut WindowCanvas, x: i32, size: i32, dir: i32| {
        let z = zoom::get();
        for row in zoom::at(y - size)..zoom::at(y + size + 1) {
            let away = ((row as f32 + 0.5) / z - 0.5 - y as f32).abs();
            let n = (size as f32 - away).max(0.) * 1.5;
            let n = (if z == 1. { n.floor() } else { n } * z) as i32;
            let width = n + zoom::thick(1) as i32;
            let left = if dir > 0 {
                zoom::at(x)
            } else {
                zoom::at(x + 1) - width
            };
            c.set_draw_color(color);
            let _ = c.fill_rect(Rect::new(left, row, width as u32, 1));
        }
    };
    let block = |c: &mut WindowCanvas, dx: i32, dy: i32, w: u32, h: u32| {
        fill(c, Rect::new(x + dx, y + dy, w, h), color)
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

        _ => unreachable!("not a transport icon"),
    }
}

fn corners(c: &mut WindowCanvas, icon: Icon, (x, y): (i32, i32), color: Color) {
    if icon == Icon::Full {
        for (sx, sy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
            line(c, (x + 7 * sx, y + 6 * sy), (x + 3 * sx, y + 6 * sy), color);
            line(c, (x + 7 * sx, y + 6 * sy), (x + 7 * sx, y + 2 * sy), color)
        }
    } else {
        for (sx, sy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
            line(c, (x + 7 * sx, y + 3 * sy), (x + 3 * sx, y + 3 * sy), color);
            line(c, (x + 3 * sx, y + 7 * sy), (x + 3 * sx, y + 3 * sy), color)
        }
    }
}

fn contrast() -> Theme {
    let (white, black) = (Color::WHITE, Color::BLACK);
    let cyan = rgb(0x55ffff);
    let gold = rgb(0xffe566);
    Theme {
        window: black,
        panel: black,
        chrome: black,
        button: black,
        button_hover: rgb(0x393939),
        down: rgb(0x505050),
        on_selection: white,
        pass: cyan,
        fail: gold,
        hover: rgb(0x393939),
        ink: white,
        muted: white,
        faint: rgb(0xbfbfbf),
        accent: cyan,
        selection: rgb(0x143f73),
        chip: rgb(0x143f73),
        on_chip: white,
        edge: white,
        outline: white,
        name: gold,
        warn: gold,
        level: cyan,
        lock: gold,
        lock_fill: black,
        on_lock: gold,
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
