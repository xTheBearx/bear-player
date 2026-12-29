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
    pub fn update(&mut self, index: usize, w: usize, h: usize, raw: &[u8]) {
        if self.last == Some(index) {
            return;
        }
        self.last = Some(index);
        self.pixels.clear();
        if self.turns == 0
            && !self.mirror
            && self.crop == 0
            && self.zoom == 0
            && self.tone == [0; 4]
        {
            return;
        }
        let mut cw = w;
        let mut ch = h;
        if self.crop != 0 {
            let r = RATIOS[self.crop].1 / self.pixel();
            cw = cw.min((h as f64 * r).round() as usize);
            ch = ch.min((w as f64 / r).round() as usize);
        }
        cw = (cw * 4 / (4 + self.zoom)).max(1);
        ch = (ch * 4 / (4 + self.zoom)).max(1);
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
        let (data, w, h) = if self.last.is_some() && !self.pixels.is_empty() {
            (self.pixels.as_slice(), self.width, self.height)
        } else {
            (raw, w, h)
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
        (data, w, h, ratio)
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
