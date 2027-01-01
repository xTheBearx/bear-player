//! Draw the equalizer axes, live levels, curve and band markers.
use super::*;
fn sample(points: &[(f32, f32)], x: i32, plate: Rect) -> (f32, f32) {
    let i = points.partition_point(|v| v.0 <= x as f32);
    match (i.checked_sub(1).map(|i| points[i]), points.get(i)) {
        (Some(a), Some(b)) => {
            let slope = (b.1 - a.1) / (b.0 - a.0);
            (a.1 + slope * (x as f32 - a.0), slope)
        }
        (Some(a), None) => (a.1, 0.),
        (None, b) => (b.map_or(plate.y() as f32, |b| b.1), 0.),
    }
}

impl Bar<'_> {
    /// The equalizer as a line across the frequencies, with a point for every
    /// band. Behind it stands the sound, before and after.
    pub(super) fn line(&mut self, r: Rect, p: &Player) {
        let sound = &p.sound;
        let (width, height) = (r.width() as f32, r.height() as f32);
        // The first and the last bar need more room than their points.
        let plate = rect(r.x() - 6, r.y(), r.width() as i32 + 12, r.height() as i32);
        let level = |db: f32| r.y() as f32 + height * (12. - db) / 24.;
        self.axes(r, plate);
        let points = (0..sound.bands()).map(|i| {
            let x = r.x() as f32 + width * across(sound.frequency(i));
            (x, level(sound.band(i) as f32))
        });
        let points = points.collect::<Vec<_>>();
        let rate = p.audio.spec().freq as f32;
        let live = !sound.ear.quiet();

        self.levels(r, p, rate, live);
        self.curve(plate, &points);
        self.markers(r, p, &points);
        self.legend(r, p, rate, live);
    }

    fn axes(&mut self, r: Rect, plate: Rect) {
        let theme = self.theme;
        let height = r.height() as f32;
        fill(self.c, plate, theme.window);
        let level = |db: f32| r.y() as f32 + height * (12. - db) / 24.;
        for db in [12, 6, 0, -6, -12] {
            let y = level(db as f32).round() as i32;
            let color = if db == 0 { theme.outline } else { theme.edge };
            fill(self.c, rect(plate.x(), y, plate.width() as i32, 1), color);
            let s = signed(db);
            let n = measure(self.f, &s, 11.);
            label(
                self.c,
                &s,
                ((plate.x() - 6 - n, y + 4), n + 4),
                (self.f, 11., theme.muted),
            )
        }
        let loud = |db: f32| r.y() as f32 + height * (db / FLOOR).clamp(0., 1.);
        for db in [0, -20, -40, -60] {
            let s = signed(db);
            let n = measure(self.f, &s, 11.);
            let (x, y) = (r.x() - 36 + WIDE - n, loud(db as f32).round() as i32 + 4);
            label(self.c, &s, ((x, y), n + 4), (self.f, 11., theme.muted))
        }
        self.frequencies(r);
    }
    fn frequencies(&mut self, r: Rect) {
        let theme = self.theme;
        let width = r.width() as f32;
        for (hz, s) in [
            (20., "20"),
            (50., "50"),
            (100., "100"),
            (200., "200"),
            (500., "500"),
            (1000., "1k"),
            (2000., "2k"),
            (5000., "5k"),
            (10000., "10k"),
            (20000., "20k"),
        ] {
            let x = r.x() + (width * across(hz)).round() as i32;
            fill(self.c, rect(x, r.y(), 1, r.height() as i32), theme.edge);
            let n = measure(self.f, s, 11.);
            let y = r.bottom() + 16;
            label(
                self.c,
                s,
                ((x - n / 2, y), n + 4),
                (self.f, 11., theme.muted),
            )
        }
    }

    fn levels(&mut self, r: Rect, p: &Player, rate: f32, live: bool) {
        let (theme, sound) = (self.theme, &p.sound);
        let (width, height) = (r.width() as f32, r.height() as f32);
        let loud = |db: f32| r.y() as f32 + height * (db / FLOOR).clamp(0., 1.);
        for (i, &hz) in BANDS.iter().enumerate().filter(|_| live) {
            let before = sound.ear.level(i);
            let after = before + sound.response(hz, rate);
            let (a, b) = (loud(before).round() as i32, loud(after).round() as i32);
            let x = r.x() + (width * across(hz)).round() as i32 - 4;
            let mut bar = |from: i32, to: i32, color| {
                if to > from {
                    fill(self.c, rect(x, from, 9, to - from), color)
                }
            };
            bar(a.max(b), r.bottom(), theme.level);
            bar(b, a, theme.warn);
            if b > a + 1 {
                look::frame(self.c, rect(x, a, 9, b - a), theme.muted)
            }
        }
    }
    fn curve(&mut self, plate: Rect, points: &[(f32, f32)]) {
        let theme = self.theme;
        // Column by column, with soft edges, on a wider dark one.
        for (wide, color) in [(3., theme.window), (1., theme.accent)] {
            for x in plate.x()..plate.right() {
                let (y, slope) = sample(points, x, plate);
                let half = wide * (1. + slope * slope).sqrt();
                let (mut a, mut b) = (y + 0.5 - half, y + 0.5 + half);
                if wide > 1. {
                    a = a.max(plate.y() as f32);
                    b = b.min(plate.bottom() as f32)
                }
                let (first, last) = (a.ceil() as i32, b.floor() as i32);
                self.column(x, (first, last), (a, b), color);
            }
        }
    }
    fn column(&mut self, x: i32, (first, last): (i32, i32), (a, b): (f32, f32), color: Color) {
        fill(self.c, rect(x, first, 1, last - first), color);
        for (y, part) in [(first - 1, first as f32 - a), (last, b - last as f32)] {
            let part = (255. * part) as u8;
            if part > 0 {
                let color = Color::RGBA(color.r, color.g, color.b, part);
                fill(self.c, rect(x, y, 1, 1), color)
            }
        }
    }
    fn markers(&mut self, r: Rect, p: &Player, points: &[(f32, f32)]) {
        let (theme, sound) = (self.theme, &p.sound);
        let spot = |v: (f32, f32)| (v.0.round() as i32, v.1.round() as i32);
        let size = if sound.fine { 2 } else { 4 };
        for &v in points {
            let (x, y) = spot(v);
            if !sound.fine {
                look::round(self.c, rect(x - 6, y - 6, 13, 13), 6, theme.window)
            }
            let r = rect(x - size, y - size, 2 * size + 1, 2 * size + 1);
            look::round(self.c, r, size, theme.accent)
        }
        let band = p.band();
        let (x, y) = spot(points[band]);
        for y in (r.y()..r.bottom()).step_by(4) {
            fill(self.c, rect(x, y, 1, 2), theme.muted)
        }
        let focus = p.ui.focus == Some(Dial::Band(band));
        let color = if focus { theme.ink } else { theme.muted };
        look::round(self.c, rect(x - 7, y - 7, 15, 15), 7, color);
        look::round(self.c, rect(x - 5, y - 5, 11, 11), 5, theme.accent);
    }
    fn legend_keys(&mut self, mut x: i32, y: i32) {
        let theme = self.theme;
        for (name, color, open) in [
            ("Sound", theme.level, false),
            ("Added", theme.warn, false),
            ("Removed", theme.muted, true),
        ] {
            let mark = rect(x, y - 10, 9, 12);
            if open {
                look::frame(self.c, mark, color)
            } else {
                fill(self.c, mark, color)
            }
            let n = measure(self.f, name, TEXT);
            label(
                self.c,
                name,
                ((x + 15, y), n + 4),
                (self.f, TEXT, theme.muted),
            );
            x += n + 29
        }
    }
    fn legend(&mut self, r: Rect, p: &Player, rate: f32, live: bool) {
        let band = p.band();
        let (theme, sound) = (self.theme, &p.sound);
        let y = r.bottom() + 38;
        let (hz, db) = (sound.frequency(band), sound.band(band) as i32);
        let mut s = format!("{}   {} dB", hertz(hz), signed(db));
        let x = r.x() - 36;
        if live {
            self.legend_keys(x, y);
            let i = if sound.fine { band } else { 3 * band + 2 };
            let told = p.ui.told.map_or(FLOOR, |v| v.1[i]);
            let level = told + sound.response(hz, rate);
            if told > FLOOR && level > FLOOR {
                s += &format!(", level {} dB", signed(level.round() as i32))
            }
        } else {
            let hint = "Drag a point, or draw across the frequencies";
            label(self.c, hint, ((x, y), 320), (self.f, TEXT, theme.muted))
        }
        let n = measure(self.f, &s, TEXT);
        let x = r.x() - 36 + WIDE - n;
        label(self.c, &s, ((x, y), n + 4), (self.f, TEXT, theme.ink));
        let r = rect(
            r.x() - 8,
            r.y() - 8,
            r.width() as i32 + 16,
            r.height() as i32 + 16,
        );
        self.buttons.push((r, Action::Line))
    }
}

#[test]
fn curve_extends_endpoint_levels_and_interpolates_inside() {
    let area = rect(5, 10, 100, 80);
    let points = [(10., 60.), (50., 40.), (70., 80.)];
    assert_eq!(sample(&[], 12, area), (10., 0.));
    assert_eq!(sample(&points, 9, area), (60., 0.));
    assert_eq!(sample(&points, 30, area), (50., -0.5));
    assert_eq!(sample(&points, 50, area), (40., 2.));
    assert_eq!(sample(&points, 70, area), (80., 0.));
}
