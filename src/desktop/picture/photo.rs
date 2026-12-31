//! Magnify image files in the viewport and blend their alpha for display.

use super::*;

type Size = (i32, i32);
const MAXIMUM: i32 = 800;
const STEP: i32 = 25;

#[derive(Clone, Copy, Default)]
enum Background {
    #[default]
    Checks,
    Black,
    White,
}

impl Background {
    const ALL: [Self; 3] = [Self::Checks, Self::Black, Self::White];

    fn name(self) -> &'static str {
        match self {
            Self::Checks => "Checkerboard",
            Self::Black => "Black",
            Self::White => "White",
        }
    }

    fn shade(self, i: usize, w: usize) -> u8 {
        match self {
            Self::Black => 0,
            Self::White => 255,
            Self::Checks => [155, 210][((i / w) / 16 + (i % w) / 16) % 2],
        }
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct View {
    pub(super) active: bool,
    steps: i32,
    native: Option<[i32; 2]>,
    // Fractions of the magnified image, independent of DPI and window size.
    offset: [f64; 2],
    held: Option<(i32, i32)>,
    background: Background,
}

impl View {
    pub(super) fn new(active: bool) -> Self {
        Self {
            active,
            ..Self::default()
        }
    }

    pub(super) fn reset(&mut self) {
        self.steps = 0;
        self.native = None;
        self.offset = [0.; 2];
        self.held = None;
    }

    pub(super) fn select_background(&mut self, i: usize) {
        self.background = Background::ALL[i]
    }

    pub(super) fn background(self) -> choices::List {
        choices::List::new(
            choices::Kind::Background,
            "Background",
            self.background as usize,
            Background::ALL.map(Background::name),
        )
    }

    pub(super) fn shade(self, i: usize, w: usize) -> u8 {
        self.background.shade(i, w)
    }

    pub(super) fn scale(self) -> i32 {
        100 + self.steps * STEP
    }

    pub(super) fn zoom(&mut self, value: i32) {
        self.native = None;
        self.steps = (value.clamp(100, MAXIMUM) - 100) / STEP;
        if self.steps == 0 {
            self.reset();
        }
    }

    fn lengths(self, (w, h): (i32, i32), ratio: f64) -> [i32; 2] {
        if let Some(size) = self.native {
            return size;
        }
        let width = w.min((h as f64 * ratio).round() as i32);
        let height = h.min((w as f64 / ratio).round() as i32);
        [width, height].map(|n| (n.max(1) * self.scale() + 50) / 100)
    }

    fn bound(part: f64, span: i32, window: i32) -> f64 {
        let edge = (span - window).max(0) as f64 / (2. * span as f64);
        part.clamp(-edge, edge)
    }

    fn area(self, (w, h): (i32, i32), ratio: f64) -> Rect {
        let [a, b] = self.lengths((w, h), ratio);
        let place = |i: usize, span: i32, limit: i32| {
            let center = Self::bound(self.offset[i], span, limit);
            let shift = (center * span as f64).round() as i32;
            if span <= limit {
                (limit - span) / 2
            } else {
                ((limit - span) / 2 + shift).clamp(limit - span, 0)
            }
        };
        Rect::new(place(0, a, w), place(1, b, h), a as u32, b as u32)
    }

    fn move_by(&mut self, delta: [i32; 2], window: (i32, i32), ratio: f64) {
        let lengths = self.lengths(window, ratio);
        for (i, size) in [window.0, window.1].into_iter().enumerate() {
            let span = lengths[i];
            let old = Self::bound(self.offset[i], span, size);
            let new = old + delta[i] as f64 / span as f64;
            self.offset[i] = Self::bound(new, span, size);
        }
    }

    // Keep the image point under the pointer when possible.
    fn wheel(&mut self, steps: i32, film: Rect, at: (i32, i32), ratio: f64) {
        let (w, h) = (film.width() as i32, film.height() as i32);
        let old = self.lengths((w, h), ratio);
        let count = (MAXIMUM - 100) / STEP;
        self.zoom(self.scale() + steps.clamp(-count, count) * STEP);
        let new = self.lengths((w, h), ratio);
        let cursor = [at.0 - film.center().x, at.1 - film.center().y];
        for (i, limit) in [w, h].into_iter().enumerate() {
            let value = Self::bound(self.offset[i], old[i], limit);
            let change = 1. / new[i] as f64 - 1. / old[i] as f64;
            let next = value + cursor[i] as f64 * change;
            self.offset[i] = Self::bound(next, new[i], limit);
        }
    }
}

impl Picture {
    pub(in crate::desktop) fn zoom_limit(&self) -> i32 {
        if self.photo.active { MAXIMUM } else { 200 }
    }

    pub(in crate::desktop) fn area(&self, wh: (i32, i32), ratio: f64) -> Rect {
        self.photo.area(wh, ratio)
    }

    pub(in crate::desktop) fn release_photo(&mut self) {
        self.photo.held = None;
    }

    pub(in crate::desktop) fn grab_photo(&mut self, x: i32, y: i32) {
        if self.photo.steps > 0 || self.photo.native.is_some() {
            self.photo.held = Some((x, y));
        }
    }

    fn ratio(&self, m: &Playback) -> f64 {
        self.image(&[], m.source.w, m.source.h).3
    }
}

impl Player {
    pub(in crate::desktop) fn zoom_key(&mut self, key: K) -> bool {
        if !self.ui.picture.photo.active || self.media.is_none() {
            return false;
        }
        if key == K::Num1 || key == K::Kp1 {
            self.actual_pixels();
            return true;
        }
        let current = self.ui.picture.photo.scale();
        let value = match key {
            K::Plus | K::Equals | K::KpPlus => current + STEP,
            K::Minus | K::KpMinus => current - STEP,
            K::Num0 | K::Kp0 => 100,
            _ => return false,
        };
        self.ui.picture.photo.zoom(value);
        true
    }

    pub(in crate::desktop) fn zoom_wheel(&mut self, n: i32) -> bool {
        let (Some(m), Some(film)) = (&self.media, self.ui.film) else {
            return false;
        };
        let (x, y) = self.ui.mouse;
        if !self.ui.picture.photo.active || !self.on_film(x, y) {
            return false;
        }
        let ratio = self.ui.picture.ratio(m);
        self.ui.picture.photo.wheel(n, film, (x, y), ratio);
        true
    }

    pub(in crate::desktop) fn pan_image(&mut self, x: i32, y: i32) -> bool {
        let (Some(m), Some(film)) = (&self.media, self.ui.film) else {
            return false;
        };
        let picture = &mut self.ui.picture;
        let Some((left, top)) = picture.photo.held else {
            return false;
        };
        let ratio = picture.ratio(m);
        let halves = if self.ui.compare.active() { 2 } else { 1 };
        let size = (
            zoom::at(film.width() as i32) / halves,
            zoom::at(film.height() as i32),
        );
        let delta = [zoom::at(x - left), zoom::at(y - top)];
        picture.photo.move_by(delta, size, ratio);
        picture.photo.held = Some((x, y));
        if delta != [0, 0] {
            self.ui.pressed = false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magnify_about_cursor_and_clamp_drag_to_edges() {
        let mut view = View::new(true);
        let size = (400, 200);
        let film = Rect::new(20, 35, 400, 200);
        view.wheel(4, film, (120, 185), 2.);
        assert_eq!(view.area(size, 2.), Rect::new(-100, -150, 800, 400));
        view.move_by([-900, 999], size, 2.);
        assert_eq!(view.area(size, 2.), Rect::new(-400, 0, 800, 400));
        view.move_by([1, -1], size, 2.);
        assert_eq!(view.area(size, 2.), Rect::new(-399, -1, 800, 400));
        // Resizing still leaves no blank space around a magnified picture.
        let resized = view.area((200, 100), 2.);
        assert!(resized.x() <= 0 && resized.right() >= 200);
        assert!(resized.y() <= 0 && resized.bottom() >= 100);
        view.wheel(-99, film, (20, 35), 2.);
        assert_eq!(view.area(size, 2.), Rect::new(0, 0, 400, 200));
    }

    #[test]
    fn letterbox_axis_stays_centered_until_it_fills_the_window() {
        let mut view = View::new(true);
        let size = (200, 120);
        view.zoom(200);
        view.move_by([100, 100], size, 0.5);
        assert_eq!(view.area(size, 0.5), Rect::new(40, 0, 120, 240));
        view.zoom(9999);
        assert_eq!(view.scale(), 800);
        view.move_by([800, 800], size, 0.5);
        assert_eq!(view.area(size, 0.5), Rect::new(0, 0, 480, 960));
    }

    #[test]
    fn next_picture_fits_and_preserves_video_settings() {
        use Adjustment::*;
        let mut p = Picture::default();
        p.adjust(Zoom(175));
        p.photo.active = true;
        p.adjust(Background(1));
        p.adjust(Zoom(675));
        p.grab_photo(50, 30);
        assert_eq!(p.zoom(), 675);
        p.turn(0, 1.);
        assert!(!p.photo.active);
        p.photo.active = true;
        assert_eq!(p.zoom(), 100);
        assert!(p.photo.held.is_none());
        assert!(p.photo.background().parent().0.contains("Black"));
        p.photo.active = false;
        assert_eq!((p.zoom(), p.zoom_limit()), (175, 200));
    }
}

impl Picture {
    pub(in crate::desktop) fn fit(&mut self) {
        self.photo.reset();
    }

    pub(in crate::desktop) fn detail(&self, m: &Playback) -> Picture {
        let mut copy = Picture {
            photo: self.photo,
            ..Picture::default()
        };
        copy.reveal(0, m, &m.output.frames[0]);
        copy
    }

    pub(in crate::desktop) fn refresh_native(&mut self, m: &Playback) {
        if self.native() && m.source.pages.1 > 1 {
            let (w, h) = self.window(m.source.w, m.source.h);
            self.photo.reset();
            self.photo.native = Some([w as i32, h as i32]);
            if self.turns % 2 == 1 {
                self.rotate_native();
            }
        }
    }

    pub(in crate::desktop) fn native(&self) -> bool {
        self.photo.native.is_some()
    }

    pub(super) fn rotate_native(&mut self) {
        if let Some(size) = &mut self.photo.native {
            size.swap(0, 1);
        }
    }

    pub(in crate::desktop) fn side_area(&self, wh: Size, m: &Playback) -> Rect {
        let mut v = self.photo;
        if v.native.is_some() {
            v.native = Some([m.source.w as i32, m.source.h as i32]);
        }
        v.area(wh, m.source.w as f64 / m.source.h as f64)
    }
}

impl Player {
    pub(in crate::desktop) fn actual_pixels(&mut self) {
        let Some(m) = &self.media else { return };
        if !self.is_photo() {
            return;
        }
        let pic = &mut self.ui.picture;
        pic.photo.reset();
        let full = m
            .source
            .photo_source
            .filter(|_| m.source.pages.1 == 1 && pic.aligned() && !pic.toned());
        let (w, h) = full.unwrap_or_else(|| pic.window(m.source.w, m.source.h));
        pic.photo.native = Some([w as i32, h as i32]);
        if pic.turns % 2 == 1 {
            pic.rotate_native();
        }
        if m.source.photo_source.is_some() && full.is_none() {
            self.msg = "Actual pixels of reduced preview".into();
        }
    }
}

#[test]
fn actual_pixels_do_not_follow_fit_or_interface_scale() {
    let mut v = View::new(true);
    v.native = Some([3000, 1800]);
    for (w, h) in [(200, 150), (4000, 3900)] {
        assert_eq!(v.area((w, h), 5. / 3.).size(), (3000, 1800));
    }
    v.zoom(100);
    assert_eq!(v.area((200, 150), 5. / 3.).size(), (200, 120));
}

#[test]
fn absolute_rotation_swaps_native_size_only_on_an_axis_change() {
    let mut p = Picture::default();
    p.photo.native = Some([120, 50]);
    for (turns, size) in [
        (2, [120, 50]),
        (3, [50, 120]),
        (1, [50, 120]),
        (0, [120, 50]),
    ] {
        p.adjust(Adjustment::Rotate(turns));
        assert_eq!(p.photo.native, Some(size));
    }
}
