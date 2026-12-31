// Switches and sliders, and the panel for the sound.
use super::*;
type Point = (i32, i32);
type Tick<'a> = (&'a str, Action, bool);
use dials::{Dial, Pill, across};
use dsp::{BANDS, Control, FLOOR};
/// Width of what the panel for the sound holds.
const WIDE: i32 = 472;
/// A number with its sign.
fn signed(v: i32) -> String {
    let sign = match v {
        0 => "",
        _ if v < 0 => "−",
        _ => "+",
    };
    format!("{sign}{}", v.abs())
}
fn hertz(f: f32) -> String {
    if f < 1000. {
        format!("{f} Hz")
    } else {
        format!("{} kHz", f / 1000.)
    }
}
impl Bar<'_> {
    /// Options on a track with a pill on the chosen one. They are as wide as
    /// their words, or else as given. Returns the width of it all.
    pub(super) fn switch(
        &mut self,
        (x, y, height): (i32, i32, i32),
        options: &[(Option<Icon>, &str, Action)],
        each: Option<i32>,
        pill: &Pill,
    ) -> i32 {
        let theme = self.theme;
        let view = options.iter().any(|v| matches!(v.2, Action::View(_)));
        let (face, size) = if view {
            (crate::ui_type::semibold(self.f), 15.)
        } else {
            (self.f, TEXT)
        };
        let mut left = x + 1;
        let spots = options.iter().map(|(icon, s, _)| {
            let n = measure(face, s, size) + if icon.is_some() { 42 } else { 24 };
            let r = rect(left, y + 1, each.unwrap_or(n), height - 2);
            left = r.right();
            r
        });
        let spots = spots.collect::<Vec<_>>();
        let width = left + 1 - x;
        look::round(self.c, rect(x, y, width, height), 3, theme.edge);
        let inside = rect(x + 1, y + 1, width - 2, height - 2);
        look::round(self.c, inside, 2, theme.window);
        for (i, r) in spots.iter().enumerate() {
            if i != pill.chosen() && r.contains_point(self.mouse) {
                look::round(self.c, *r, 2, theme.hover)
            }
        }
        let at = pill.at().clamp(0., spots.len() as f32 - 1.);
        let (a, b) = (spots[at.floor() as usize], spots[at.ceil() as usize]);
        let between = |a: i32, b: i32| a + ((b - a) as f32 * at.fract()).round() as i32;
        let (l, r) = (between(a.x(), b.x()), between(a.right(), b.right()));
        let r = rect(l + 1, y + 2, r - l - 2, height - 4);
        look::round(self.c, r, 2, theme.lock);
        let r = rect(r.x() + 1, r.y() + 1, r.width() as i32 - 2, height - 6);
        look::round(self.c, r, 1, theme.lock_fill);
        for (i, ((icon, s, a), r)) in options.iter().zip(&spots).enumerate() {
            let color = if i == pill.chosen() {
                theme.on_lock
            } else {
                theme.ink
            };
            let n = measure(face, s, size);
            let mut x = r.center().x - n / 2;
            if let Some(icon) = icon {
                theme.icon(self.c, *icon, (r.x() + 18, r.center().y), color);
                x = r.x() + 31
            }
            let y = r.center().y + 4;
            label(self.c, face, s, (x, y), size, color, n + 4);
            self.labels.mark(self.buttons.len(), s, i == pill.chosen());
            self.buttons.push((*r, *a))
        }
        width
    }
    /// A slider. The track is given by its left end, its middle and its length.
    fn track(&mut self, dial: Dial, (x, y, size): (i32, i32, i32), p: &Player) {
        let theme = self.theme;
        let level = p.level(dial);
        let place = |v| (size as f32 * level.part(v)).round() as i32;
        let (at, zero) = (place(level.value), place(level.zero));
        fill(self.c, rect(x, y - 1, size, 3), theme.outline);
        if level.low < level.zero {
            fill(self.c, rect(x + zero, y - 4, 1, 9), theme.outline)
        }
        if at != zero {
            let r = rect(x + at.min(zero), y - 1, (at - zero).abs(), 3);
            fill(self.c, r, theme.accent)
        }
        if p.ui.focus == Some(dial) {
            look::round(self.c, rect(x + at - 8, y - 8, 17, 17), 8, theme.ink)
        }
        theme.thumb(self.c, x + at, y, 6);
        let r = rect(x - 8, y - 12, size + 16, 24);
        self.buttons.push((r, Action::Slide(dial)))
    }
    /// The equalizer as a line across the frequencies, with a point for every
    /// band. Behind it stands the sound, before and after.
    fn line(&mut self, r: Rect, p: &Player) {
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
        let (width, height) = (r.width() as f32, r.height() as f32);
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
                self.f,
                &s,
                (plate.x() - 6 - n, y + 4),
                11.,
                theme.muted,
                n + 4,
            )
        }
        let loud = |db: f32| r.y() as f32 + height * (db / FLOOR).clamp(0., 1.);
        for db in [0, -20, -40, -60] {
            let s = signed(db);
            let n = measure(self.f, &s, 11.);
            let (x, y) = (r.x() - 36 + WIDE - n, loud(db as f32).round() as i32 + 4);
            label(self.c, self.f, &s, (x, y), 11., theme.muted, n + 4)
        }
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
            label(self.c, self.f, s, (x - n / 2, y), 11., theme.muted, n + 4)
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
                let i = points.partition_point(|v| v.0 <= x as f32);
                let (y, slope) = match (i.checked_sub(1).map(|i| points[i]), points.get(i)) {
                    (Some(a), Some(b)) => {
                        let slope = (b.1 - a.1) / (b.0 - a.0);
                        (a.1 + slope * (x as f32 - a.0), slope)
                    }
                    (Some(a), None) => (a.1, 0.),
                    (None, b) => (b.map_or(plate.y() as f32, |b| b.1), 0.),
                };
                let half = wide * (1. + slope * slope).sqrt();
                let (mut a, mut b) = (y + 0.5 - half, y + 0.5 + half);
                if wide > 1. {
                    a = a.max(plate.y() as f32);
                    b = b.min(plate.bottom() as f32)
                }
                let (first, last) = (a.ceil() as i32, b.floor() as i32);
                fill(self.c, rect(x, first, 1, last - first), color);
                for (y, part) in [(first - 1, first as f32 - a), (last, b - last as f32)] {
                    let part = (255. * part) as u8;
                    if part > 0 {
                        let color = Color::RGBA(color.r, color.g, color.b, part);
                        fill(self.c, rect(x, y, 1, 1), color)
                    }
                }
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
    fn legend(&mut self, r: Rect, p: &Player, rate: f32, live: bool) {
        let band = p.band();
        let (theme, sound) = (self.theme, &p.sound);
        let y = r.bottom() + 38;
        let (hz, db) = (sound.frequency(band), sound.band(band) as i32);
        let mut s = format!("{}   {} dB", hertz(hz), signed(db));
        let mut x = r.x() - 36;
        if live {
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
                label(self.c, self.f, name, (x + 15, y), TEXT, theme.muted, n + 4);
                x += n + 29
            }
            let i = if sound.fine { band } else { 3 * band + 2 };
            let told = p.ui.told.map_or(FLOOR, |v| v.1[i]);
            let level = told + sound.response(hz, rate);
            if told > FLOOR && level > FLOOR {
                s += &format!(", level {} dB", signed(level.round() as i32))
            }
        } else {
            let hint = "Drag a point, or draw across the frequencies";
            label(self.c, self.f, hint, (x, y), TEXT, theme.muted, 320)
        }
        let n = measure(self.f, &s, TEXT);
        let x = r.x() - 36 + WIDE - n;
        label(self.c, self.f, &s, (x, y), TEXT, theme.ink, n + 4);
        let r = rect(
            r.x() - 8,
            r.y() - 8,
            r.width() as i32 + 16,
            r.height() as i32 + 16,
        );
        self.buttons.push((r, Action::Line))
    }
    /// A slider with its name before it and its value after it.
    pub(super) fn dial(&mut self, r: Rect, name: &str, room: i32, dial: Dial, p: &Player) {
        let theme = self.theme;
        let v = p.level(dial).value;
        let value = match dial {
            Dial::Zoom => format!("{v} %"),
            Dial::Delay => signed(v) + " ms",
            Dial::Bass | Dial::Treble => signed(v) + " dB",
            _ => signed(v),
        };
        let y = r.center().y;
        label(self.c, self.f, name, (r.x(), y + 4), TEXT, theme.ink, room);
        let n = measure(self.f, &value, TEXT);
        let x = r.right() - n;
        label(self.c, self.f, &value, (x, y + 4), TEXT, theme.ink, n + 4);
        let size = r.width() as i32 - room - 72;
        self.labels.mark(self.buttons.len(), name, false);
        self.track(dial, (r.x() + room, y, size), p)
    }
    pub(super) fn tick(&mut self, pos: Point, item: Tick<'_>) -> i32 {
        let (s, a, active) = item;
        let (x, y) = pos;
        let theme = self.theme;
        let n = measure(self.f, s, TEXT);
        use look::tokens::{INDICATOR, INDICATOR_GAP};
        let inset = INDICATOR + INDICATOR_GAP;
        let r = rect(x, y, n + inset + 2, 24);
        let square = rect(x, y + 5, INDICATOR, INDICATOR);
        let disabled = matches!(a, Action::Keep);
        if active {
            fill(
                self.c,
                square,
                if disabled { theme.faint } else { theme.accent },
            );
            look::tick(self.c, x + 3, y + 12, Color::WHITE);
        } else {
            if !disabled && r.contains_point(self.mouse) {
                fill(self.c, square, theme.hover);
            }
            look::frame(self.c, square, theme.outline);
        }
        let ink = if disabled { theme.faint } else { theme.ink };
        label(self.c, self.f, s, (x + inset, y + 16), TEXT, ink, n + 4);
        self.labels.check(self.buttons.len(), s, active);
        self.buttons.push((r, a));
        r.width() as i32
    }
}

impl Bar<'_> {
    /// Shared dialog frame. The body begins 36 units below the top edge.
    pub(super) fn dialog(&mut self, area: Rect, title: &str, cancel: Action) {
        let theme = self.theme;
        let (x, y, width) = (area.x(), area.y(), area.width() as i32);
        if let Ok((w, h)) = zoom::size(self.c) {
            let screen = rect(0, 0, w, h);
            fill(self.c, screen, look::tokens::SCRIM);
            self.buttons.push((screen, cancel));
        }
        fill(self.c, area, theme.accent);
        let inside = rect(x + 2, y + 2, width - 4, area.height() as i32 - 4);
        fill(self.c, inside, theme.panel);
        self.buttons.push((area, Action::Keep));
        let title_height = look::tokens::DIALOG_TITLE;
        fill(
            self.c,
            rect(x + 2, y + 2, width - 4, title_height),
            theme.button,
        );
        fill(self.c, rect(x, y + 34, width, 2), theme.accent);
        let at = (x + look::tokens::DIALOG_MARGIN + 2, y + 23);
        let face = crate::ui_type::semibold(self.f);
        label(self.c, face, title, at, 15., theme.ink, width - 50);
        self.cross(rect(area.right() - 34, y + 2, 32, 32), cancel);
    }

    pub(super) fn sound(&mut self, (w, h): (i32, i32), p: &Player) {
        let cancel = Action::FinishSound(false);
        if w < WIDE + 36 || h < 400 {
            let area = rect(4, (h - 84) / 2, w - 8, 84);
            self.dialog(area, "Sound", cancel);
            let at = (area.x() + 12, area.y() + 64);
            let hint = "Enlarge the window to edit";
            label(self.c, self.f, hint, at, TEXT, self.theme.ink, w - 32);
            return;
        }
        let (area, tall) = sound_layout(w, h);
        self.dialog(area, "Equalizer and effects", cancel);
        let (x, y) = (area.x() + 18, area.y());
        for (i, (name, dial)) in [
            ("Bass", Dial::Bass),
            ("Treble", Dial::Treble),
            ("Sound delay", Dial::Delay),
        ]
        .into_iter()
        .enumerate()
        {
            let r = rect(x, y + 42 + 28 * i as i32, WIDE, 28);
            self.dial(r, name, 88, dial, p)
        }
        self.equalizer((x, y + 140), tall, p);
        self.effects(x, y + 225 + tall, p);
        self.sound_buttons(x, area.bottom() - 39, p.playing);
    }

    fn equalizer(&mut self, (x, y): (i32, i32), tall: i32, p: &Player) {
        let (edge, ink) = (self.theme.edge, self.theme.ink);
        fill(self.c, rect(x, y - 8, WIDE, 1), edge);
        label(self.c, self.f, "Equalizer, dB", (x, y + 16), TEXT, ink, 200);
        let bands = |fine| Action::Sound(Control::Bands(fine));
        let options = [
            (None, "10 bands", bands(false)),
            (None, "31 bands", bands(true)),
        ];
        let at = (x + WIDE - 162, y, 24);
        self.switch(at, &options, Some(80), &p.ui.pills[1]);
        self.line(rect(x + 36, y + 36, WIDE - 76, tall), p);
    }

    fn effects(&mut self, x: i32, y: i32, p: &Player) {
        let (edge, ink) = (self.theme.edge, self.theme.ink);
        fill(self.c, rect(x, y, WIDE, 1), edge);
        label(self.c, self.f, "Dynamics", (x, y + 24), TEXT, ink, 200);
        let kind = |i| Action::Sound(Control::Dynamics(i));
        let options = [
            (None, "Off", kind(0)),
            (None, "Compress", kind(1)),
            (None, "Night", kind(2)),
        ];
        let at = (x + WIDE - 242, y + 8, 24);
        self.switch(at, &options, Some(80), &p.ui.pills[2]);
        let sound = &p.sound;
        let mut left = x;
        for (name, control, active) in [
            ("Normalize loudness", Control::Level, sound.level),
            ("ReplayGain track", Control::Replay, sound.replay),
            ("Show spectrum", Control::Spectrum, sound.spectrum),
        ] {
            let action = Action::Sound(control);
            left += self.tick((left, y + 38), (name, action, active)) + 20
        }
    }

    fn sound_buttons(&mut self, x: i32, y: i32, playing: bool) {
        fill(self.c, rect(x, y - 9, WIDE, 1), self.theme.edge);
        let reset = Action::Sound(Control::Reset);
        let pause = Action::Key(K::Space);
        let label = if playing {
            "Pause preview"
        } else {
            "Play preview"
        };
        self.button(rect(x, y, 108, 28), "Reset sound", reset, false);
        self.button(rect(x + 116, y, 118, 28), label, pause, false);
        let apply = rect(x + WIDE - 168, y, 80, 28);
        let cancel = rect(x + WIDE - 80, y, 80, 28);
        self.primary(apply, "Apply", Action::FinishSound(true));
        self.button(cancel, "Cancel", Action::FinishSound(false), false);
    }
}

/// Only the equalizer graph grows as the window gets taller.
fn sound_layout(w: i32, h: i32) -> (Rect, i32) {
    let tall = (h - 362).clamp(60, 175);
    let (width, height) = (WIDE + 36, tall + 340);
    let area = rect((w - width) / 2, (h - height) / 2, width, height);
    (area, tall)
}

#[test]
fn equalizer_and_footer_fit_the_smallest_player_window() {
    for (w, h) in [(860, 480), (1100, 680), (3840, 2160)] {
        let (frame, plot) = sound_layout(w, h);
        let at = frame.center();
        assert!((at.x - w / 2).abs() <= 1 && (at.y - h / 2).abs() <= 1);
        assert!(frame.x() > 0 && frame.y() > 0);
        assert!(frame.right() < w && frame.bottom() < h);
        assert!(frame.y() + 287 + plot < frame.bottom() - 39);
    }
}
