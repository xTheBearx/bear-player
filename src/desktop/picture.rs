//! Apply picture geometry, tone controls and display conversions.

use super::*;
mod photo;
mod pixels;
use pixels::rotated_size;
#[derive(Clone, Copy)]
pub enum Adjustment {
    Background(usize),
    Rotate(usize),
    Mirror,
    Crop(usize),
    /// In percent.
    Zoom(i32),
    Aspect(usize),
    Tone(usize, i32),
    Reset,
}
#[derive(Default)]
pub struct Picture {
    /// The graphics card turns, mirrors and crops.
    pub card: bool,
    turns: usize,
    mirror: bool,
    crop: usize,
    photo: photo::View,
    zoom: usize,
    aspect: usize,
    tone: [i32; 4],
    last: Option<usize>,
    /// Width of a pixel over its height, or 0 for square ones.
    pixel: f64,
    pixels: Vec<u8>,
    width: usize,
    height: usize,
}
const RATIOS: [(&str, f64); 5] = [
    ("Source", 0.),
    ("4:3", 4. / 3.),
    ("16:9", 16. / 9.),
    ("1.85", 1.85),
    ("2.39", 2.39),
];
/// How a texture gets on the screen.
#[derive(Clone, Copy, Default)]
pub struct Place {
    part: Option<Rect>,
    turns: usize,
    flip: (bool, bool),
}
impl Place {
    /// Corners of an area on the screen and what they show of a picture, both
    /// across and down, for a strip of triangles.
    pub fn corners(self, (w, h): (usize, usize), area: Rect) -> [[f32; 4]; 4] {
        let part = self.part.unwrap_or(Rect::new(0, 0, w as u32, h as u32));
        [(0., 0.), (1., 0.), (0., 1.), (1., 1.)].map(|(x, y): (f32, f32)| {
            let (mut u, mut v) = match self.turns {
                0 => (x, y),
                1 => (y, 1. - x),
                2 => (1. - x, 1. - y),
                _ => (1. - y, x),
            };
            if self.flip.0 {
                u = 1. - u
            }
            if self.flip.1 {
                v = 1. - v
            }
            [
                area.x() as f32 + x * area.width() as f32,
                area.y() as f32 + y * area.height() as f32,
                (part.x() as f32 + u * part.width() as f32) / w as f32,
                (part.y() as f32 + v * part.height() as f32) / h as f32,
            ]
        })
    }
    /// Draw into an area that has the size after turning.
    pub fn draw(
        self,
        c: &mut WindowCanvas,
        tex: &sdl2::render::Texture,
        area: Rect,
    ) -> Result<(), String> {
        if self.turns == 0 && self.flip == (false, false) {
            return c.copy(tex, self.part, area);
        }
        let [x, y] = [area.x(), area.y()].map(|v| v as f32);
        let [w, h] = [area.width(), area.height()].map(|v| v as f32);
        let (a, b) = rotated_size(self.turns, (w, h));
        // It turns around the middle.
        let area = sdl2::rect::FRect::new(x + (w - a) / 2., y + (h - b) / 2., a, b);
        let angle = 90. * self.turns as f64;
        c.copy_ex_f(tex, self.part, area, angle, None, self.flip.0, self.flip.1)
    }
}
impl Picture {
    pub fn aligned(&self) -> bool {
        let cropped = self.crop != 0 || self.video_zoom() != 0;
        self.turns == 0 && !self.mirror && !cropped
    }
    pub fn reset_frame(&mut self) {
        self.last = None;
    }
    pub fn adjust(&mut self, a: Adjustment) {
        // The viewport changes without rebuilding the source pixels.
        if let Adjustment::Zoom(v) = a
            && self.photo.active
        {
            self.photo.zoom(v);
            return;
        }
        self.reset_frame();
        match a {
            Adjustment::Background(i) => self.photo.select_background(i),
            Adjustment::Rotate(i) => self.rotate(i),
            Adjustment::Mirror => self.mirror = !self.mirror,
            Adjustment::Crop(i) => self.crop = i,
            Adjustment::Zoom(v) => self.zoom = ((v - 100) / 25).clamp(0, 4) as usize,
            Adjustment::Aspect(i) => self.aspect = i,
            Adjustment::Tone(i, v) => self.tone[i] = v.clamp(-10, 10),
            Adjustment::Reset => {
                *self = Self {
                    photo: photo::View::new(self.photo.active),
                    card: self.card,
                    pixel: self.pixel,
                    ..Self::default()
                }
            }
        }
    }
    fn rotate(&mut self, turns: usize) {
        if self.turns % 2 != turns % 2 {
            self.rotate_native();
        }
        self.turns = turns;
    }

    pub(super) fn options(&self, kind: choices::Kind) -> choices::List {
        use choices::{Kind::*, List};
        let ratios = || RATIOS.map(|r| r.0);
        match kind {
            Rotation => {
                let names = ["0°", "90°", "180°", "270°"];
                List::new(kind, "Rotate", self.turns, names)
            }
            Aspect => List::new(kind, "Aspect ratio", self.aspect, ratios()),
            Crop => List::new(kind, "Crop", self.crop, ratios()),
            Background => self.photo.background(),
            _ => unreachable!("not a picture choice"),
        }
    }

    pub(super) fn menu(&self) -> Vec<(String, Action, bool)> {
        use choices::Kind::*;
        let row = |kind| self.options(kind).parent();
        let mirror = Action::Adjust(Adjustment::Mirror);
        let mut items = vec![
            row(Rotation),
            ("Mirror".into(), mirror, self.mirror),
            row(Crop),
            row(Aspect),
        ];
        if self.photo.active {
            items.push(row(Background));
            let fit = Action::Adjust(Adjustment::Zoom(100));
            items.push(("Fit image    Ctrl+0".into(), fit, false));
        }
        items
    }
    pub fn tone(&self, i: usize) -> i32 {
        self.tone[i]
    }
    /// In percent.
    pub fn zoom(&self) -> i32 {
        if self.photo.active {
            self.photo.scale()
        } else {
            100 + 25 * self.zoom as i32
        }
    }
    fn video_zoom(&self) -> usize {
        if self.photo.active { 0 } else { self.zoom }
    }
    fn pixel(&self) -> f64 {
        if self.pixel > 0. { self.pixel } else { 1. }
    }
    /// The turn and the shape of pixels a new file asks for.
    pub fn turn(&mut self, turns: usize, pixel: f64) {
        self.photo.reset();
        self.photo.active = false;
        self.turns = turns % 4;
        self.pixel = pixel;
        self.last = None
    }
    /// Whether every pixel changes its colour.
    pub fn toned(&self) -> bool {
        self.tone != [0; 4]
    }
    /// Size of the part that is shown.
    fn window(&self, w: usize, h: usize) -> (usize, usize) {
        let (mut cw, mut ch) = (w, h);
        if self.crop != 0 {
            let r = RATIOS[self.crop].1 / self.pixel();
            cw = cw.min((h as f64 * r).round() as usize);
            ch = ch.min((w as f64 / r).round() as usize);
        }
        let part = |n: usize| (n * 4 / (4 + self.video_zoom())).max(1);
        (part(cw), part(ch))
    }
    /// What is left for the graphics card to do.
    pub fn place(&self, w: usize, h: usize) -> Place {
        if !self.pixels.is_empty() || self.aligned() {
            return Place::default();
        }
        let (cw, ch) = self.window(w, h);
        // The card mirrors first and turns after that.
        let side = self.turns % 2 == 1;
        Place {
            part: Some(Rect::new(
                ((w - cw) / 2) as i32,
                ((h - ch) / 2) as i32,
                cw as u32,
                ch as u32,
            )),
            turns: self.turns,
            flip: (self.mirror && !side, self.mirror && side),
        }
    }
    /// The picture as it is shown, for a file.
    pub fn still(&self, w: usize, h: usize, raw: &[u8]) -> (Vec<u8>, usize, usize) {
        let mut own = Self {
            card: false,
            last: None,
            pixels: vec![],
            ..*self
        };
        own.update(0, w, h, raw);
        if own.pixels.is_empty() {
            (raw.to_vec(), w, h)
        } else {
            (own.pixels, own.width, own.height)
        }
    }
    pub fn update(&mut self, index: usize, w: usize, h: usize, raw: &[u8]) {
        self.render(index, (w, h), raw, None);
    }
    pub fn image<'a>(&'a self, raw: &'a [u8], w: usize, h: usize) -> (&'a [u8], usize, usize, f64) {
        let done = self.last.is_some() && !self.pixels.is_empty();
        let (data, w, h) = if done {
            (self.pixels.as_slice(), self.width, self.height)
        } else {
            (raw, w, h)
        };
        let size = (w, h);
        // The shape on the screen.
        let (w, h) = if self.card && !done {
            let (w, h) = self.window(w, h);
            rotated_size(self.turns, (w, h))
        } else {
            (w, h)
        };
        let ratio = if self.aspect == 0 {
            let pixel = self.pixel();
            let pixel = if self.turns.is_multiple_of(2) {
                pixel
            } else {
                1. / pixel
            };
            w as f64 / h as f64 * pixel
        } else {
            RATIOS[self.aspect].1
        };
        (data, size.0, size.1, ratio)
    }
}
#[test]
fn rotated_mirrored_and_toned() {
    use Adjustment::*;
    let mut p = Picture::default();
    let raw = [1, 2, 3, 4, 5, 6];
    p.adjust(Rotate(1));
    p.update(0, 2, 1, &raw);
    assert_eq!(p.image(&raw, 2, 1), (&raw[..], 1, 2, 0.5));
    p.turn(1, 2.);
    p.update(0, 2, 1, &raw);
    assert_eq!(p.image(&raw, 2, 1).3, 0.25);
    p.turn(0, 2.);
    assert_eq!(p.image(&raw, 2, 1).3, 4.);
    p.turn(1, 1.);
    p.adjust(Reset);
    p.adjust(Mirror);
    p.update(0, 2, 1, &raw);
    assert_eq!(p.pixels, [4, 5, 6, 1, 2, 3]);
    p.adjust(Tone(0, 10));
    p.update(0, 2, 1, &raw);
    assert!(p.pixels[0] > 130);
    p.adjust(Zoom(125));
    p.adjust(Crop(1));
    p.update(1, 2, 1, &raw);
    assert_eq!(p.pixels.len(), 3);
}

#[cfg(test)]
mod parity;
#[cfg(test)]
pub(super) use parity::card_draws_the_same;
