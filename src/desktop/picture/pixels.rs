//! Prepare RGB display frames with rotation, tone and transparency.

use super::*;
use bear_player::Photo;
use photo::View;

pub(super) fn rotated_size<T>(turns: usize, (w, h): (T, T)) -> (T, T) {
    if turns.is_multiple_of(2) {
        (w, h)
    } else {
        (h, w)
    }
}

/// Composite native samples before rounding to the SDL display precision.
fn blend(p: &Photo, (i, w): (usize, usize), v: View, rgb: [u8; 3]) -> [u8; 3] {
    let bg = v.shade(i, w);
    if let Some(samples) = p.rgba16.get(4 * i..4 * i + 4) {
        let alpha = samples[3] as u64;
        const DEN: u64 = 65_535 * 257;
        return std::array::from_fn(|channel| {
            let color = samples[channel] as u64 * alpha;
            let matte = bg as u64 * 257 * (65_535 - alpha);
            ((color + matte + DEN / 2) / DEN) as u8
        });
    }
    let a = p.alpha[i] as u16;
    rgb.map(|c| ((c as u16 * a + bg as u16 * (255 - a) + 127) / 255) as u8)
}

impl Picture {
    pub(crate) fn reveal(&mut self, i: usize, m: &Playback, raw: &[u8]) {
        self.photo.active = m.source.still || m.output.photo.is_some();
        let photo = m.output.photo.as_ref().filter(|v| !v.alpha.is_empty());
        let frame = if self.photo.active {
            m.output.shown.unwrap_or(i)
        } else {
            i
        };
        self.render(frame, (m.source.w, m.source.h), raw, photo);
    }

    pub(super) fn render(
        &mut self,
        index: usize,
        (w, h): (usize, usize),
        raw: &[u8],
        photo: Option<&bear_player::Photo>,
    ) {
        if self.last == Some(index) {
            return;
        }
        self.last = Some(index);
        self.pixels.clear();
        if photo.is_none() && !self.toned() && (self.card || self.aligned()) {
            return;
        }
        let (cw, ch) = self.window(w, h);
        let (dw, dh) = rotated_size(self.turns, (cw, ch));
        self.width = dw;
        self.height = dh;
        self.pixels.resize(dw * dh * 3, 0);
        self.paint((w, h), (cw, ch), raw, photo);
    }
    fn paint(
        &mut self,
        (w, h): (usize, usize),
        (cw, ch): (usize, usize),
        raw: &[u8],
        photo: Option<&bear_player::Photo>,
    ) {
        let lut = self.toned().then(|| self.tone_curve());
        for y in 0..ch {
            for x in 0..cw {
                let off = 3 * ((y + (h - ch) / 2) * w + x + (w - cw) / 2);
                let dest = self.address(x, y);
                let rgb = [raw[off], raw[off + 1], raw[off + 2]];
                let rgb = if let Some(image) = photo {
                    blend(image, (off / 3, w), self.photo, rgb)
                } else {
                    rgb
                };
                let out = lut.as_ref().map_or(rgb, |t| self.tone_pixel(rgb, t));
                self.pixels[dest..dest + 3].copy_from_slice(&out);
            }
        }
    }

    fn address(&self, x: usize, y: usize) -> usize {
        let (dw, dh) = (self.width, self.height);
        let (dx, dy) = match self.turns {
            0 => (x, y),
            1 => (dw - 1 - y, x),
            2 => (dw - 1 - x, dh - 1 - y),
            _ => (y, dh - 1 - x),
        };
        let dx = if self.mirror { dw - 1 - dx } else { dx };
        3 * (dy * dw + dx)
    }

    fn tone_pixel(&self, rgb: [u8; 3], lut: &[u8; 256]) -> [u8; 3] {
        let [r, g, b] = rgb.map(i32::from);
        let gray = (77 * r + 150 * g + 29 * b) >> 8;
        rgb.map(|v| {
            let value = i32::from(v);
            let adjusted = value + (value - gray) * self.tone[2] / 10;
            lut[adjusted.clamp(0, 255) as usize]
        })
    }

    fn tone_curve(&self) -> [u8; 256] {
        let [light, contrast, _, gamma] = self.tone;
        let slope = 1. + contrast as f32 / 10.;
        std::array::from_fn(|v| {
            let n = (v as f32 - 127.5) * slope + 127.5 + light as f32 * 12.75;
            let value = (n / 255.)
                .clamp(0., 1.)
                .powf(2f32.powf(-gamma as f32 / 10.));
            (value * 255.).round() as u8
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_and_colour_follow_rotation_without_changing_the_source() {
        let mut p = Picture {
            card: true,
            photo: View::new(true),
            ..Picture::default()
        };
        let image = Photo {
            depth: 8,
            alpha: vec![0, 128, 255],
            ..Photo::default()
        };
        let rgb = [0, 200, 0, 255, 0, 0, 0, 0, 255];
        p.adjust(Adjustment::Rotate(1));
        p.adjust(Adjustment::Background(1));
        p.render(0, (3, 1), &rgb, Some(&image));
        assert_eq!(p.image(&rgb, 3, 1).1, 1);
        assert_eq!(p.pixels, [0, 0, 0, 128, 0, 0, 0, 0, 255]);
        p.adjust(Adjustment::Background(2));
        p.render(0, (3, 1), &rgb, Some(&image));
        assert_eq!(p.pixels, [255, 255, 255, 255, 127, 127, 0, 0, 255]);
        p.adjust(Adjustment::Background(0));
        assert_ne!(p.photo.shade(0, 32), p.photo.shade(16, 32));
        assert_eq!(p.still(3, 1, &rgb).0, rgb);
    }

    #[test]
    fn alpha_uses_full_precision_before_rounding_for_sdl() {
        let image = Photo {
            depth: 16,
            alpha: vec![128],
            rgba16: [65_535, 256, 0, 32_768].into(),
        };
        let mut view = View::new(true);
        view.select_background(1);
        let rgb = blend(&image, (0, 1), view, [255, 1, 0]);
        assert_eq!(rgb, [128, 0, 0]);
    }
}

#[test]
fn quarter_turns_swap_screen_axes_without_rounding() {
    for turns in [0, 2] {
        assert_eq!(rotated_size(turns, (8, 5)), (8, 5));
    }
    for turns in [1, 3] {
        assert_eq!(rotated_size(turns, (8.5, 5.5)), (5.5, 8.5));
    }
}
