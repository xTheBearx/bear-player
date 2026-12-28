// Window decoration only. Media textures, exported frames and subtitle
// colors deliberately do not go through the interface palette.
use super::*;
use sdl2::render::{Texture, TextureCreator};
use sdl2::video::WindowContext;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Skin {
    #[default]
    Northern,
    Swiss,
    HiFi,
    Alchemy,
    Tech,
    Deco,
}

#[derive(Clone, Copy)]
pub(super) struct Theme {
    pub skin: Skin,
    pub panel: Color,
    pub key: Color,
    pub hover: Color,
    pub ink: Color,
    pub muted: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub edge: Color,
    pub radius: i32,
}
fn rgb(hex: u32) -> Color {
    Color::RGB((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}
fn mix(a: Color, b: Color, f: f32) -> Color {
    let t = f.clamp(0., 1.);
    let blend = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color::RGB(blend(a.r, b.r), blend(a.g, b.g), blend(a.b, b.b))
}
impl Skin {
    pub const ALL: &'static [Self] = &[
        Self::Northern,
        Self::Deco,
        Self::Tech,
        Self::Alchemy,
        Self::HiFi,
        Self::Swiss,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Northern => "Northern Lights",
            Self::Swiss => "Swiss Modern",
            Self::HiFi => "Analog Hi-Fi",
            Self::Alchemy => "Alchemical",
            Self::Tech => "Technological",
            Self::Deco => "Art Deco",
        }
    }
    pub fn theme(self, custom: Option<usize>) -> Theme {
        // Panel, control, hover, text, secondary, highlight, divider.
        let (colors, radius) = match self {
            Self::Deco => (
                [
                    0x071f1c, 0x0d3029, 0x19433a, 0xfff2d4, 0xcabc96, 0xf2c678, 0x937445,
                ],
                1,
            ),
            Self::Tech => (
                [
                    0x101c28, 0x1c2d3e, 0x284452, 0xe1f6ff, 0x9bbaca, 0x36e7ff, 0x4d718a,
                ],
                0,
            ),
            Self::Alchemy => (
                [
                    0x17142c, 0x2c2140, 0x493460, 0xfff4d9, 0xc5b5d3, 0xf1c278, 0x977347,
                ],
                6,
            ),
            Self::HiFi => (
                [
                    0xf5eddd, 0xe1dace, 0xead1ae, 0x211e1b, 0x51493c, 0xa03b0a, 0x92887b,
                ],
                3,
            ),
            Self::Swiss => (
                [
                    0xfaf9f6, 0xfaf9f6, 0xeae5df, 0x131313, 0x565554, 0xc62c09, 0xbcb9b3,
                ],
                0,
            ),
            Self::Northern => (
                [
                    0x0b2426, 0x183b3c, 0x285353, 0xeffff9, 0xa0c6bf, 0x7ff5bf, 0x366361,
                ],
                9,
            ),
        };
        let [panel, key, hover, ink, muted, native, edge] = colors.map(rgb);
        let light = matches!(self, Skin::HiFi | Skin::Swiss);
        let accent = custom
            .and_then(|i| COLORS.get(i))
            .copied()
            .map(|v| if light { mix(v, Color::BLACK, 0.55) } else { v })
            .unwrap_or(native);
        Theme {
            skin: self,
            panel,
            key,
            hover,
            ink,
            muted,
            accent,
            on_accent: if light { Color::WHITE } else { rgb(0x081719) },
            edge,
            radius,
        }
    }
}

fn line(c: &mut WindowCanvas, a: (i32, i32), b: (i32, i32), color: Color) {
    c.set_draw_color(color);
    let _ = c.draw_line(a, b);
}
fn round(c: &mut WindowCanvas, r: Rect, radius: i32, color: Color) {
    let d = radius.min(r.width() as i32 / 2).min(r.height() as i32 / 2);
    if d == 0 {
        return fill(c, r, color);
    }
    if r.height() > 2 * d as u32 {
        fill(
            c,
            Rect::new(r.x(), r.y() + d, r.width(), r.height() - 2 * d as u32),
            color,
        );
    }
    for y in 0..d {
        let dy = d as f32 - y as f32 - 0.5;
        let inset = d - ((d * d) as f32 - dy * dy).sqrt().round() as i32;
        for row in [r.top() + y, r.bottom() - 1 - y] {
            line(
                c,
                (r.left() + inset, row),
                (r.right() - 1 - inset, row),
                color,
            );
        }
    }
}
fn disc(c: &mut WindowCanvas, x: i32, y: i32, r: i32, color: Color) {
    round(
        c,
        Rect::new(x - r, y - r, (2 * r) as u32, (2 * r) as u32),
        r,
        color,
    )
}

// Cache only the two decorative strips, independent of the video frame rate.
pub(super) struct Chrome<'a> {
    width: u32,
    skin: Skin,
    accent: Color,
    texture: Texture<'a>,
}
impl Theme {
    pub fn stage_accent(self) -> Color {
        if self.on_accent == Color::WHITE {
            mix(self.accent, Color::WHITE, 0.55)
        } else {
            self.accent
        }
    }
    pub fn strips<'a>(
        self,
        c: &mut WindowCanvas,
        creator: &'a TextureCreator<WindowContext>,
        cache: &mut Option<Chrome<'a>>,
        width: u32,
        bottom: i32,
    ) {
        if !cache
            .as_ref()
            .is_some_and(|v| v.width == width && v.skin == self.skin && v.accent == self.accent)
        {
            *cache = None;
            if let Ok(mut texture) =
                creator.create_texture_streaming(PixelFormatEnum::RGB24, width, 168)
            {
                let result = texture.with_lock(None, |buf, pitch| {
                    for x in 0..width as usize {
                        let u = x as f32 / width as f32;
                        let wave = 0.47 + 0.24 * (u * 12.).sin() + 0.08 * (u * 33.).cos();
                        let curtain = 0.5 + 0.24 * (u * 72.).cos() + 0.08 * (u * 351.).sin();
                        for row in 0..168 {
                            let top = row < 56;
                            let y = if top { row } else { row - 56 };
                            let t = y as f32 / if top { 56. } else { 112. };
                            let color = match self.skin {
                                Skin::Deco => {
                                    let glint = (1. - (u - 0.63).abs() * 4.).max(0.);
                                    mix(
                                        rgb(0x030f0f),
                                        rgb(0x12513e),
                                        0.16 + 0.4 * glint + 0.2 * (1. - t),
                                    )
                                }
                                Skin::Tech => {
                                    let surface = if top { 0.36 } else { 0.18 };
                                    let brushed = if row % 3 == 0 { 0.03 } else { 0. };
                                    mix(rgb(0x08111a), rgb(0x436079), surface * (1. - t) + brushed)
                                }
                                Skin::Alchemy => {
                                    let dusk =
                                        mix(rgb(0x0b1022), rgb(0x302045), wave * 0.65 + t * 0.24);
                                    mix(dusk, rgb(0x504264), curtain * 0.10)
                                }
                                Skin::HiFi => {
                                    if y < 5 || (top && y > 50) || (!top && y > 106) {
                                        mix(
                                            rgb(0x52260f),
                                            rgb(0xb57746),
                                            curtain * 0.5 + (row % 3) as f32 * 0.15,
                                        )
                                    } else {
                                        let grain =
                                            ((x * 17 + row * 31 + x / 23) % 19) as f32 / 300.;
                                        mix(
                                            rgb(0xa59d96),
                                            rgb(0xfffcf2),
                                            0.3 + 0.35 * (1. - t) + grain + (row % 3) as f32 * 0.03,
                                        )
                                    }
                                }
                                Skin::Swiss => self.panel,
                                Skin::Northern => {
                                    let delta = wave - t;
                                    let light = if delta < 0. {
                                        (1. + delta * 8.).max(0.)
                                    } else {
                                        (1. - delta * 1.8).max(0.)
                                    };
                                    let sky = mix(rgb(0x07151f), rgb(0x144044), 1. - t);
                                    mix(
                                        sky,
                                        self.accent,
                                        light * curtain * if top { 0.51 } else { 0.19 },
                                    )
                                }
                            };
                            let at = row * pitch + x * 3;
                            buf[at..at + 3].copy_from_slice(&[color.r, color.g, color.b]);
                        }
                    }
                });
                if result.is_ok() {
                    *cache = Some(Chrome {
                        width,
                        skin: self.skin,
                        accent: self.accent,
                        texture,
                    })
                }
            }
        }
        for (src, dst, h) in [(0, 0, 56), (56, bottom, 112)] {
            let r = Rect::new(0, dst, width, h);
            if !cache
                .as_ref()
                .is_some_and(|v| c.copy(&v.texture, Rect::new(0, src, width, h), r).is_ok())
            {
                fill(c, r, self.panel)
            }
        }
        let w = width as i32;
        for y in [55, bottom] {
            line(c, (0, y), (w - 1, y), self.edge)
        }
        self.ornament(c, w, bottom);
    }
    fn ornament(self, c: &mut WindowCanvas, w: i32, bottom: i32) {
        match self.skin {
            Skin::Deco => {
                let gold = self.accent;
                for y in [2, 5, 51, bottom + 106, bottom + 109] {
                    line(c, (12, y), (w - 13, y), self.edge);
                }
                for (x, dx) in [(3, 1), (w - 4, -1)] {
                    for (y, dy) in [(2, 1), (bottom + 109, -1)] {
                        for i in 0..3 {
                            let j = i * 4;
                            line(
                                c,
                                (x + j * dx, y + (12 - j) * dy),
                                (x + j * dx, y + (21 - j) * dy),
                                gold,
                            );
                            line(
                                c,
                                (x + j * dx, y + (12 - j) * dy),
                                (x + (j + 5) * dx, y + (12 - j) * dy),
                                gold,
                            );
                        }
                    }
                }
                if w >= 960 {
                    fan(c, (w + 378) / 2, 51, 42, gold);
                }
                if w > 1060 {
                    fan(c, w - 75, bottom + 69, 37, self.edge)
                }
            }
            Skin::Tech => {
                for yy in [52, bottom + 107] {
                    let cut = (w / 3).max(99);
                    line(c, (4, yy), (cut, yy), self.accent);
                    line(c, (cut, yy), (cut + 5, yy - 5), self.accent);
                    line(c, (cut + 5, yy - 5), (w - 14, yy - 5), self.edge);
                    for j in 0..7 {
                        let x = w - 64 + j * 7;
                        line(c, (x, yy - 4), (x - 4, yy + 1), self.muted)
                    }
                }
                for x in (634..w - 258).step_by(9) {
                    line(c, (x - 5, 34), (x + 2, 20), self.edge);
                    line(c, (x - 4, 34), (x + 3, 20), self.key)
                }
                if w > 905 {
                    disc(c, w - 253, 28, 4, rgb(0xff9135))
                }
                for x in [5, w - 6] {
                    for yy in [6, bottom + 101] {
                        disc(c, x, yy, 4, self.edge);
                        line(c, (x - 2, yy + 1), (x + 1, yy - 2), self.panel)
                    }
                }
            }
            Skin::Alchemy => {
                for y in [3, 52, bottom + 108] {
                    line(c, (10, y), (w - 11, y), self.edge);
                    for x in [9, w - 10] {
                        diamond(c, x, y, 3, self.accent)
                    }
                }
                for i in 0..w / 13 {
                    let x = (i * 173 + 53) % w;
                    let y = bottom + 24 + (i * 97) % 80;
                    if y < bottom + 30 || y > bottom + 73 && x > w - 120 {
                        line(c, (x, y), (x + 1, y), self.edge)
                    }
                }
                if w >= 1000 {
                    let mid = (w + 378) / 2;
                    for phase in -2i32..=2 {
                        let x = mid + phase * 25;
                        disc(c, x, 28, 9, self.accent);
                        if phase != 0 {
                            disc(
                                c,
                                x + phase.signum() * (14 - phase.abs() * 5),
                                28,
                                9,
                                rgb(0x1c1931),
                            )
                        }
                    }
                }
            }
            Skin::HiFi => {
                for y in [7, 48, bottom + 7, bottom + 104] {
                    line(c, (1, y), (w - 1, y), self.edge)
                }
                for x in (635..w - 265).step_by(9) {
                    for j in 0..3 {
                        line(
                            c,
                            (x + j, 37),
                            (x + 7 + j, 19),
                            if j == 0 { self.edge } else { self.ink },
                        )
                    }
                }
            }
            Skin::Swiss => {
                for x in [238, 548, w - 244] {
                    line(c, (x, 15), (x, 40), self.edge)
                }
                if w > 975 {
                    let x = (w + 378) / 2;
                    for i in 0..6 {
                        fill(
                            c,
                            Rect::new(x - 28 + i * 10, 22, 6, 12),
                            if i == 0 { self.accent } else { self.ink },
                        );
                    }
                }
                line(c, (0, bottom), (w - 1, bottom), self.ink);
            }
            Skin::Northern => {
                for i in 1..w / 14 {
                    let x = i * 14;
                    let y = 3 + (i * 37 % 49);
                    line(c, (x, y), (x + 1, y), mix(self.panel, self.ink, 0.5));
                }
            }
        }
    }
    pub fn idle(self, c: &mut WindowCanvas, w: i32, h: i32) {
        if h < 220 || w < 480 {
            return;
        }
        let x = w * 3 / 4;
        let y = h / 3;
        match self.skin {
            Skin::Deco => {
                let gold = self.accent;
                for i in [5, 10] {
                    c.set_draw_color(self.edge);
                    let _ = c.draw_rect(Rect::new(i, i, (w - 2 * i) as u32, (h - 2 * i) as u32));
                }
                let r = (w / 6).min(h / 3).min(132);
                fan(c, x, h / 2, r, gold);
                for i in 0..6 {
                    let dx = 12 + i * 9;
                    line(
                        c,
                        (x - dx, h / 2 + i * 6),
                        (x + dx, h / 2 + i * 6),
                        self.edge,
                    )
                }
                diamond(c, x, h / 2, 8, gold);
            }
            Skin::Tech => {
                let y = h / 2;
                let r = (w / 7).min(h / 3).min(112);
                for i in (-r..=r).step_by(16) {
                    line(c, (x + i, y - r), (x + i, y + r), self.key);
                    line(c, (x - r, y + i), (x + r, y + i), self.key);
                }
                for i in 0..120 {
                    let a = i as f32 * std::f32::consts::TAU / 120.;
                    let major = i % 10 == 0;
                    line(
                        c,
                        polar(x, y, r, a),
                        polar(x, y, r - if major { 11 } else { 4 }, a),
                        if major { self.accent } else { self.edge },
                    );
                    if i % 30 < 23 {
                        line(
                            c,
                            polar(x, y, r - 20, a),
                            polar(x, y, r - 20, a + 0.056),
                            self.accent,
                        )
                    }
                }
                for n in -13i32..=13 {
                    let amp = (0.5 + 0.4 * (n as f32 * 2.3).cos()) * (14 - n.abs()) as f32;
                    let v = (amp * r as f32 / 30.) as i32 + 1;
                    fill(
                        c,
                        Rect::new(x + n * 3, y - v, 2, (2 * v) as u32),
                        self.accent,
                    );
                }
            }
            Skin::Alchemy => {
                let y = h / 2;
                let r = (w / 6).min(h / 3).min(120);
                for i in 0..70 {
                    let px = x - r + (i * 139) % (2 * r);
                    let py = y - r + (i * 71) % (2 * r);
                    diamond(c, px, py, if i % 12 == 0 { 2 } else { 1 }, self.edge)
                }
                astrolabe(c, x, y, r, self.accent);
                disc(c, x, y, r / 3, self.accent);
                disc(c, x + r / 7, y - r / 11, r / 3, rgb(0x211936));
            }
            Skin::HiFi => {
                let y = h / 2;
                let r = (w / 7).min(h / 3).min(120);
                disc(c, x, y, r, rgb(0x766453));
                disc(c, x, y, r - 2, rgb(0x101418));
                for i in (r / 3..r - 4).step_by(4) {
                    for j in 0..100 {
                        let a = j as f32 * std::f32::consts::TAU / 100.;
                        line(
                            c,
                            polar(x, y, i, a),
                            polar(x, y, i, a + 0.066),
                            mix(rgb(0x1f222a), rgb(0x575353), (a * 2.).cos().abs().powi(5)),
                        );
                    }
                }
                disc(c, x, y, r / 3, rgb(0xe17428));
                disc(c, x, y, 5, rgb(0x17161a));
            }
            Skin::Swiss => {
                let y = h / 2;
                let r = (w / 7).min(h / 3).min(105);
                disc(c, x, y, r, self.accent);
                for dy in -r / 2..=r / 2 {
                    line(
                        c,
                        (x - r / 4, y + dy),
                        (x + r / 2 - 3 * dy.abs() / 2, y + dy),
                        self.panel,
                    )
                }
                for j in 0..3 {
                    let yy = y + r + 10 + j * 5;
                    line(c, (x - r, yy), (x + r, yy), self.ink)
                }
            }
            Skin::Northern => {
                for i in 0..h {
                    let t = i as f32 / h as f32;
                    line(c, (0, i), (w - 1, i), mix(rgb(0x07131f), self.panel, t));
                }
                for i in 0..w / 9 {
                    let px = (i * 163 + 37) % w;
                    let py = (i * i * 17 + 5) % (h * 2 / 3);
                    if px > 350 || py < h / 4 {
                        line(c, (px, py), (px + 1, py), self.muted)
                    }
                }
                disc(c, x, y, 24, self.accent);
                disc(c, x + 9, y - 6, 23, mix(rgb(0x07131f), self.panel, 0.33));
                for layer in 0..3 {
                    let col = mix(self.accent, rgb(0x061525), 0.78 + layer as f32 * 0.1);
                    let mut last = (0, h - 10);
                    for i in 1..=32 {
                        let point = (
                            i * w / 32,
                            h - (h / 15) * (3 - layer) - (i * 47 + layer * 31) % 31,
                        );
                        for j in last.0..point.0 {
                            let k = last.1 + (point.1 - last.1) * (j - last.0) / (point.0 - last.0);
                            line(c, (j, k), (j, h - 1), col)
                        }
                        last = point;
                    }
                }
            }
        }
    }
    pub fn bear(self, c: &mut WindowCanvas, x: i32, y: i32) {
        for side in [-1, 1] {
            let mut last = (x, y - 10);
            for (dx, dy) in [
                (7, -10),
                (11, -14),
                (15, -12),
                (15, -8),
                (12, -5),
                (13, 2),
                (6, 11),
                (0, 13),
                (0, 7),
                (4, 3),
                (0, 3),
            ] {
                let next = (x + side * dx, y + dy);
                line(c, last, next, self.accent);
                last = next;
            }
            line(
                c,
                (x + side * 10, y - 4),
                (x + side * 3, y + 1),
                self.accent,
            );
            disc(c, x + side * 6, y, 2, self.accent);
        }
    }
    pub fn keycap(self, c: &mut WindowCanvas, r: Rect, active: bool, hover: bool) {
        let color = if active {
            self.accent
        } else if hover {
            self.hover
        } else {
            self.key
        };
        let border = if hover {
            self.ink
        } else if active {
            self.accent
        } else {
            self.edge
        };
        if self.skin == Skin::Tech {
            bevel(c, r, border, color);
            return;
        }
        if self.skin == Skin::Swiss {
            fill(c, r, color);
            if hover {
                line(
                    c,
                    (r.left(), r.bottom() - 1),
                    (r.right() - 1, r.bottom() - 1),
                    border,
                )
            }
            return;
        }
        round(c, r, self.radius, border);
        round(
            c,
            Rect::new(r.x() + 1, r.y() + 1, r.width() - 2, r.height() - 2),
            self.radius.saturating_sub(1).max(0),
            color,
        );
    }
    pub fn thumb(self, c: &mut WindowCanvas, x: i32, y: i32) {
        if self.skin == Skin::Deco {
            diamond(c, x, y, 10, self.panel);
            diamond(c, x, y, 8, self.accent);
            return;
        }
        if self.skin == Skin::Tech {
            fill(c, Rect::new(x - 5, y - 8, 10, 16), self.accent);
            line(c, (x, y - 5), (x, y + 5), self.on_accent);
            return;
        }
        if self.skin == Skin::Alchemy {
            for i in -8i32..=8 {
                let h = if i == 0 { 11 } else { 8 / i.abs() - 1 };
                line(c, (x + i, y - h), (x + i, y + h), self.accent)
            }
            diamond(c, x, y, 3, self.ink);
            return;
        }
        if self.skin == Skin::Swiss {
            disc(c, x, y, 8, self.accent);
            return;
        }
        if self.skin == Skin::HiFi {
            disc(c, x, y, 10, self.ink);
            disc(c, x, y, 9, self.edge);
            disc(c, x, y, 7, self.panel);
            return;
        }
        disc(c, x, y, 9, self.panel);
        disc(c, x, y, 7, self.accent);
    }
    pub fn transport(self, c: &mut WindowCanvas, r: Rect, key: K, playing: bool, hover: bool) {
        let x = r.center().x;
        let y = r.center().y;
        let primary = key == K::Space;
        if self.skin == Skin::HiFi {
            round(c, r, 4, rgb(0x181615));
            let face = Rect::new(r.x() + 2, r.y() + 2, r.width() - 4, r.height() - 6);
            round(
                c,
                face,
                2,
                if hover { rgb(0x5d544b) } else { rgb(0x302d2a) },
            );
            line(
                c,
                (r.left() + 4, r.top() + 2),
                (r.right() - 5, r.top() + 2),
                self.edge,
            );
            if primary {
                line(c, (x - 14, y + 12), (x + 14, y + 12), rgb(0xffad4b))
            }
        } else if self.skin == Skin::Swiss && primary {
            disc(c, x, y, 22, if hover { self.ink } else { self.accent });
        } else if self.skin == Skin::Deco && primary {
            disc(c, x, y, 22, self.accent);
            disc(c, x, y, 21, self.panel);
            for i in 0..40 {
                let a = i as f32 * std::f32::consts::TAU / 40.;
                line(c, polar(x, y, 12, a), polar(x, y, 20, a), self.accent);
            }
            disc(c, x, y, 13, if hover { self.ink } else { self.accent });
        } else if self.skin == Skin::Tech && primary {
            bevel(c, r, if hover { self.ink } else { self.edge }, self.accent);
            line(c, (x - 24, y - 13), (x + 28, y - 13), self.ink);
        } else if self.skin == Skin::Alchemy && primary {
            disc(c, x, y, 23, self.panel);
            astrolabe(c, x, y, 22, self.accent);
            disc(c, x, y, 15, self.accent);
            disc(
                c,
                x,
                y,
                14,
                if hover { rgb(0x8852b5) } else { rgb(0x592e78) },
            );
        } else if primary {
            disc(c, x, y, 22, if hover { self.ink } else { self.edge });
            disc(c, x, y, 19, self.accent);
        } else {
            self.keycap(c, r, false, hover);
        }
        let fg = if self.skin == Skin::HiFi {
            self.panel
        } else if primary && self.skin != Skin::Alchemy {
            self.on_accent
        } else {
            self.ink
        };
        if primary && playing {
            for dx in [-6, 2] {
                fill(c, Rect::new(x + dx, y - 8, 4, 16), fg)
            }
        } else if key == K::S {
            fill(c, Rect::new(x - 6, y - 6, 12, 12), fg)
        } else {
            let dir = if key == K::P { -1 } else { 1 };
            let size = if primary { 9 } else { 7 };
            for j in -size..=size {
                line(
                    c,
                    (x - 5 * dir, y + j),
                    (x + ((size - j.abs()) * 3 / 2 - 4) * dir, y + j),
                    fg,
                )
            }
            if !primary {
                fill(c, Rect::new(x + 8 * dir - 1, y - 7, 2, 15), fg)
            }
        }
    }
}

fn polar(x: i32, y: i32, r: i32, angle: f32) -> (i32, i32) {
    (
        x + (angle.cos() * r as f32).round() as i32,
        y + (angle.sin() * r as f32).round() as i32,
    )
}
fn fan(c: &mut WindowCanvas, x: i32, y: i32, r: i32, gold: Color) {
    let mut last = (x - r, y);
    for i in 0i32..=18 {
        let a = std::f32::consts::PI * (1. + i as f32 / 18.);
        let end = polar(x, y, r - (i - 9).abs() * r / 40, a);
        line(c, last, (end.0, last.1), gold);
        line(c, (end.0, last.1), end, gold);
        line(c, (x, y), end, gold);
        last = end;
    }
}
fn diamond(c: &mut WindowCanvas, x: i32, y: i32, r: i32, color: Color) {
    for j in -r..=r {
        let w = r - j.abs();
        line(c, (x - w, y + j), (x + w, y + j), color)
    }
}

fn bevel(c: &mut WindowCanvas, r: Rect, edge: Color, color: Color) {
    let (x, y, l, b) = (r.left(), r.top(), r.right() - 1, r.bottom() - 1);
    for i in 0..2 {
        let col = if i == 0 { edge } else { color };
        fill(
            c,
            Rect::new(x + i, y + 7, r.width() - 2 * i as u32, r.height() - 14),
            col,
        );
        for j in i..7 {
            line(c, (x + 7 - j + i, y + j), (l - i, y + j), col);
            line(c, (x + i, b - j), (l - 7 + j - i, b - j), col);
        }
    }
}

fn astrolabe(c: &mut WindowCanvas, x: i32, y: i32, r: i32, metal: Color) {
    let step = std::f32::consts::TAU / 120.;
    for i in 0..120 {
        let a = i as f32 * step;
        for radius in [r, r * 4 / 5] {
            line(
                c,
                polar(x, y, radius, a),
                polar(x, y, radius, a + step),
                metal,
            )
        }
        if i % 5 == 0 {
            line(c, polar(x, y, r * 9 / 10, a), polar(x, y, r, a), metal)
        }
        if i % 15 == 0 {
            let (dx, dy) = polar(x, y, r, a);
            diamond(c, dx, dy, if r > 40 { 4 } else { 2 }, metal);
            line(
                c,
                polar(x, y, r * 4 / 5, a),
                polar(x, y, r * 4 / 5, a + 45. * step),
                metal,
            );
        }
    }
}

impl Theme {
    pub fn stereo(self, c: &mut WindowCanvas, x: i32, y: i32, p: &Player) {
        let mut peaks = [0f32; 2];
        if p.playing
            && let Some(m) = &p.media
        {
            let index = ((p.pos * m.rate as f64) as usize).saturating_sub(m.origin());
            if let Some(samples) = m.samples.get(index..) {
                for frame in samples.iter().take(1024) {
                    for i in 0..2 {
                        peaks[i] = peaks[i].max(frame[i].abs() * p.volume);
                    }
                }
            }
        }
        for (i, level) in peaks.into_iter().enumerate() {
            let center = x + i as i32 * 65;
            round(c, Rect::new(center - 31, y - 18, 62, 36), 4, self.ink);
            round(c, Rect::new(center - 28, y - 15, 56, 29), 2, rgb(0xffcb76));
            for j in 0..=12 {
                let a = -2.38 + j as f32 * 0.135;
                line(
                    c,
                    polar(center, y + 14, 26, a),
                    polar(center, y + 14, if j % 3 == 0 { 21 } else { 24 }, a),
                    if j >= 10 { self.accent } else { self.ink },
                );
            }
            let a = -2.38 + 1.62 * level.clamp(0., 1.).sqrt();
            line(c, (center, y + 13), polar(center, y + 14, 24, a), self.ink);
        }
        let x = x + 136;
        for j in 0..=20 {
            let a = 2.36 + 4.71 * j as f32 / 20.;
            line(c, polar(x, y, 21, a), polar(x, y, 23, a), self.ink);
        }
        disc(c, x, y, 19, self.ink);
        disc(c, x, y, 17, self.edge);
        disc(c, x, y, 15, self.panel);
        let a = 2.36 + 4.71 * p.volume;
        line(c, polar(x, y, 8, a), polar(x, y, 16, a), self.accent);
    }
}
