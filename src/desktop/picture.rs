use super::*;
#[derive(Clone, Copy)]
pub enum Adjustment {
    Rotate,
    Mirror,
    Crop,
    Zoom,
    Aspect,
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
        let (a, b) = if self.turns % 2 == 0 { (w, h) } else { (h, w) };
        // It turns around the middle.
        let area = sdl2::rect::FRect::new(x + (w - a) / 2., y + (h - b) / 2., a, b);
        let angle = 90. * self.turns as f64;
        c.copy_ex_f(tex, self.part, area, angle, None, self.flip.0, self.flip.1)
    }
}
impl Picture {
    pub fn aligned(&self) -> bool {
        self.turns == 0 && !self.mirror && self.crop == 0 && self.zoom == 0
    }
    pub fn reset_frame(&mut self) {
        self.last = None;
    }
    pub fn adjust(&mut self, a: Adjustment) {
        self.reset_frame();
        match a {
            Adjustment::Rotate => self.turns = (self.turns + 1) % 4,
            Adjustment::Mirror => self.mirror = !self.mirror,
            Adjustment::Crop => self.crop = (self.crop + 1) % RATIOS.len(),
            Adjustment::Zoom => self.zoom = (self.zoom + 1) % 5,
            Adjustment::Aspect => self.aspect = (self.aspect + 1) % RATIOS.len(),
            Adjustment::Tone(i, d) => self.tone[i] = (self.tone[i] + d).clamp(-10, 10),
            Adjustment::Reset => {
                *self = Self {
                    card: self.card,
                    pixel: self.pixel,
                    ..Self::default()
                }
            }
        }
    }
    pub(super) fn menu(&self, items: &mut Vec<(String, Action, bool)>) {
        use Adjustment::*;
        for (label, a) in [
            (format!("Rotate    {}°", 90 * self.turns), Rotate),
            (
                format!("Mirror    {}", if self.mirror { "On" } else { "Off" }),
                Mirror,
            ),
            (format!("Crop    {}", RATIOS[self.crop].0), Crop),
            (format!("Zoom    {}%", 100 + self.zoom * 25), Zoom),
            (format!("Aspect    {}", RATIOS[self.aspect].0), Aspect),
        ] {
            items.push((label, Action::Adjust(a), false))
        }
        for (i, name) in ["Brightness", "Contrast", "Saturation", "Gamma"]
            .iter()
            .enumerate()
        {
            for d in [-1, 1] {
                items.push((
                    format!(
                        "{}    {}    {:+}",
                        if d < 0 { "−" } else { "+" },
                        name,
                        self.tone[i]
                    ),
                    Action::Adjust(Tone(i, d)),
                    false,
                ));
            }
        }
        items.push(("Reset picture".into(), Action::Adjust(Reset), false))
    }
    fn pixel(&self) -> f64 {
        if self.pixel > 0. { self.pixel } else { 1. }
    }
    /// The turn and the shape of pixels a new file asks for.
    pub fn turn(&mut self, turns: usize, pixel: f64) {
        self.turns = turns;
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
        let part = |n: usize| (n * 4 / (4 + self.zoom)).max(1);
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
        if self.last == Some(index) {
            return;
        }
        self.last = Some(index);
        self.pixels.clear();
        if !self.toned() && (self.card || self.aligned()) {
            return;
        }
        let (cw, ch) = self.window(w, h);
        let (dw, dh) = if self.turns % 2 == 0 {
            (cw, ch)
        } else {
            (ch, cw)
        };
        self.width = dw;
        self.height = dh;
        self.pixels.resize(dw * dh * 3, 0);
        let [light, contrast, sat, gamma] = self.tone;
        let lut: [u8; 256] = std::array::from_fn(|v| {
            let n =
                ((v as f32 - 127.5) * (1. + contrast as f32 / 10.) + 127.5 + light as f32 * 12.75)
                    / 255.;
            (n.clamp(0., 1.).powf(2f32.powf(-gamma as f32 / 10.)) * 255.).round() as u8
        });
        for y in 0..ch {
            for x in 0..cw {
                let off = 3 * ((y + (h - ch) / 2) * w + x + (w - cw) / 2);
                let (dx, dy) = match self.turns {
                    0 => (x, y),
                    1 => (ch - 1 - y, x),
                    2 => (cw - 1 - x, ch - 1 - y),
                    _ => (y, cw - 1 - x),
                };
                let dx = if self.mirror { dw - 1 - dx } else { dx };
                let dest = 3 * (dy * dw + dx);
                let rgb = &raw[off..off + 3];
                let gray = (77 * rgb[0] as i32 + 150 * rgb[1] as i32 + 29 * rgb[2] as i32) >> 8;
                for j in 0..3 {
                    let v = rgb[j] as i32;
                    self.pixels[dest + j] = lut[(v + (v - gray) * sat / 10).clamp(0, 255) as usize];
                }
            }
        }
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
            if self.turns % 2 == 0 { (w, h) } else { (h, w) }
        } else {
            (w, h)
        };
        let ratio = if self.aspect == 0 {
            let pixel = self.pixel();
            let pixel = if self.turns % 2 == 0 {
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
    p.adjust(Rotate);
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
    p.adjust(Zoom);
    p.adjust(Crop);
    p.update(1, 2, 1, &raw);
    assert_eq!(p.pixels.len(), 3);
}
/// What the card draws equals what the processor makes, for colours that are
/// flat in blocks.
#[cfg(test)]
pub fn card_draws_the_same(video: &sdl2::VideoSubsystem) {
    use bear_player::Planes;
    let (w, h) = (96, 64);
    let block = |x: usize, y: usize| (x / 8 * 37 + y / 8 * 91) % 160;
    let mut yuv = vec![];
    for (div, a, b) in [(1, 1, 40), (2, 3, 48), (2, 7, 48)] {
        for y in 0..h / div {
            for x in 0..w / div {
                yuv.push((block(x * div, y * div) * a % 160 + b) as u8)
            }
        }
    }
    for software in [true, false] {
        let window = video.window("Card", 200, 200).build().unwrap();
        let builder = window.into_canvas();
        let builder = if software {
            builder.software()
        } else {
            builder
        };
        let mut c = builder.build().unwrap();
        println!("{}", c.info().name);
        let software = c.info().name == "software";
        let creator = c.texture_creator();
        for planes in [Planes::Standard, Planes::High, Planes::Full] {
            let rgb = planes.rgb(&yuv, w, h).unwrap();
            view::colours(planes);
            let mut tex = creator
                .create_texture_streaming(PixelFormatEnum::IYUV, w as u32, h as u32)
                .unwrap();
            let (y, rest) = yuv.split_at(w * h);
            let (u, v) = rest.split_at(w * h / 4);
            tex.update_yuv(None, y, w, u, w / 2, v, w / 2).unwrap();
            for case in 0..4 * 2 * 5 * 3 {
                let mut p = Picture {
                    card: true,
                    turns: case % 4,
                    mirror: case / 4 % 2 == 1,
                    crop: case / 8 % 5,
                    zoom: case / 40 * 2,
                    pixel: 1.,
                    ..Picture::default()
                };
                p.update(0, w, h, &rgb);
                let (want, dw, dh) = p.still(w, h, &rgb);
                let ratio = p.image(&rgb, w, h).3;
                assert!((ratio - dw as f64 / dh as f64).abs() < 1e-9);
                c.set_draw_color(Color::RGB(1, 2, 3));
                c.clear();
                let area = Rect::new(20, 30, dw as u32, dh as u32);
                p.place(w, h).draw(&mut c, &tex, area).unwrap();
                let have = c.read_pixels(area, PixelFormatEnum::RGB24).unwrap();
                // Edges of blocks may be filtered or lie between two pixels.
                let near = |i: usize| {
                    let [x, y] = [i % dw, i / dw];
                    // The software renderer rounds places.
                    if software && (x < 2 || y < 2 || x + 2 >= dw || y + 2 >= dh) {
                        return false;
                    }
                    let around = |x: usize, y: usize| &want[3 * (y * dw + x)..][..3];
                    let own = around(x, y);
                    (x.saturating_sub(2)..(x + 3).min(dw)).all(|x| {
                        (y.saturating_sub(2)..(y + 3).min(dh)).all(|y| around(x, y) == own)
                    })
                };
                let mut seen = 0;
                for i in (0..dw * dh).filter(|&i| near(i)) {
                    seen += 1;
                    for k in 3 * i..3 * i + 3 {
                        let off = want[k].abs_diff(have[k]);
                        assert!(off < 4, "{planes:?} {case} {dw}x{dh} {i} {k} {off}")
                    }
                }
                assert!(seen > dw * dh / 8, "{case} {seen}")
            }
        }
    }
}
