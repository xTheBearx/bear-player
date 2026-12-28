// Window decoration only. Media textures, exported frames and subtitle
// colors deliberately do not go through the interface palette.
use super::*;
use sdl2::render::{Texture, TextureCreator};
use sdl2::video::WindowContext;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Skin {
    #[default]
    Northern,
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
    pub const ALL: &'static [Self] = &[Self::Northern, Self::Deco];
    pub fn name(self) -> &'static str {
        match self {
            Self::Northern => "Northern Lights",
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
            Self::Northern => (
                [
                    0x0b2426, 0x183b3c, 0x285353, 0xeffff9, 0xa0c6bf, 0x7ff5bf, 0x366361,
                ],
                9,
            ),
        };
        let [panel, key, hover, ink, muted, native, edge] = colors.map(rgb);
        let accent = custom
            .and_then(|i| COLORS.get(i))
            .copied()
            .unwrap_or(native);
        Theme {
            skin: self,
            panel,
            key,
            hover,
            ink,
            muted,
            accent,
            on_accent: rgb(0x081719),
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
        self.accent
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
        disc(c, x, y, 9, self.panel);
        disc(c, x, y, 7, self.accent);
    }
    pub fn transport(self, c: &mut WindowCanvas, r: Rect, key: K, playing: bool, hover: bool) {
        let x = r.center().x;
        let y = r.center().y;
        let primary = key == K::Space;
        if self.skin == Skin::Deco && primary {
            disc(c, x, y, 22, self.accent);
            disc(c, x, y, 21, self.panel);
            for i in 0..40 {
                let a = i as f32 * std::f32::consts::TAU / 40.;
                line(c, polar(x, y, 12, a), polar(x, y, 20, a), self.accent);
            }
            disc(c, x, y, 13, if hover { self.ink } else { self.accent });
        } else if primary {
            disc(c, x, y, 22, if hover { self.ink } else { self.edge });
            disc(c, x, y, 19, self.accent);
        } else {
            self.keycap(c, r, false, hover);
        }
        let fg = if primary { self.on_accent } else { self.ink };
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
