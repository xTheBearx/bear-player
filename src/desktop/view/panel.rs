// Switches and sliders, and the panel for the sound.
use super::*;
mod graph;
mod switch;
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
    /// A slider with its name before it and its value after it.
    pub(super) fn dial(&mut self, r: Rect, (name, room): (&str, i32), dial: Dial, p: &Player) {
        let theme = self.theme;
        let v = p.level(dial).value;
        let value = match dial {
            Dial::Zoom => format!("{v} %"),
            Dial::Delay => signed(v) + " ms",
            Dial::Bass | Dial::Treble => signed(v) + " dB",
            _ => signed(v),
        };
        let y = r.center().y;
        label(
            self.c,
            name,
            ((r.x(), y + 4), room),
            (self.f, TEXT, theme.ink),
        );
        let n = measure(self.f, &value, TEXT);
        let x = r.right() - n;
        label(
            self.c,
            &value,
            ((x, y + 4), n + 4),
            (self.f, TEXT, theme.ink),
        );
        let size = r.width() as i32 - room - 72;
        self.labels.mark(self.buttons.len(), name, false);
        self.track(dial, (r.x() + room, y, size), p)
    }
    fn tick(&mut self, (x, y): Point, item: Tick<'_>) -> i32 {
        use look::tokens::{INDICATOR, INDICATOR_GAP};
        let width = measure(self.f, item.0, TEXT) + INDICATOR + INDICATOR_GAP + 2;
        self.draw_tick(rect(x, y, width, 24), item, 0, self.theme.ink);
        width
    }

    /// The checkbox and the space to the right of its text are one target.
    pub(super) fn tick_row(&mut self, r: Rect, item: Tick<'_>) {
        let theme = self.theme;
        let enabled = !matches!(item.1, Action::Keep);
        let ink = if enabled && item.2 {
            fill(self.c, r, theme.selection);
            theme.on_selection
        } else {
            if enabled && r.contains_point(self.mouse) {
                fill(self.c, r, theme.hover);
            }
            theme.ink
        };
        self.draw_tick(r, item, 4, ink);
    }

    fn draw_tick(&mut self, r: Rect, (s, a, active): Tick<'_>, pad: i32, ink: Color) {
        use look::tokens::{INDICATOR, INDICATOR_GAP};
        let (x, y) = (r.x() + pad, r.center().y);
        let theme = self.theme;
        let inset = INDICATOR + INDICATOR_GAP;
        let square = rect(x, y - INDICATOR / 2, INDICATOR, INDICATOR);
        let disabled = matches!(a, Action::Keep);
        if active {
            let fill_color = if disabled { theme.faint } else { theme.accent };
            fill(self.c, square, fill_color);
            look::tick(self.c, x + 3, y, Color::WHITE);
        } else {
            if !disabled && r.contains_point(self.mouse) {
                fill(self.c, square, theme.hover);
            }
            look::frame(self.c, square, theme.outline);
        }
        let ink = if disabled { theme.faint } else { ink };
        let room = r.right() - x - inset + 2;
        label(self.c, s, ((x + inset, y + 4), room), (self.f, TEXT, ink));
        self.labels.check(self.buttons.len(), s, active);
        self.buttons.push((r, a));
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
        label(self.c, title, (at, width - 50), (face, 15., theme.ink));
        self.cross(rect(area.right() - 34, y + 2, 32, 32), cancel);
    }

    pub(super) fn sound(&mut self, (w, h): (i32, i32), p: &Player) {
        let cancel = Action::FinishSound(false);
        if w < WIDE + 36 || h < 400 {
            let area = rect(4, (h - 84) / 2, w - 8, 84);
            self.dialog(area, "Sound", cancel);
            let at = (area.x() + 12, area.y() + 64);
            let hint = "Enlarge the window to edit";
            label(self.c, hint, (at, w - 32), (self.f, TEXT, self.theme.ink));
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
            self.dial(r, (name, 88), dial, p)
        }
        self.equalizer((x, y + 140), tall, p);
        self.effects(x, y + 225 + tall, p);
        self.sound_buttons(x, area.bottom() - 39, p.playing);
    }

    fn equalizer(&mut self, (x, y): (i32, i32), tall: i32, p: &Player) {
        let (edge, ink) = (self.theme.edge, self.theme.ink);
        fill(self.c, rect(x, y - 8, WIDE, 1), edge);
        label(
            self.c,
            "Equalizer, dB",
            ((x, y + 16), 200),
            (self.f, TEXT, ink),
        );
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
        label(self.c, "Dynamics", ((x, y + 24), 200), (self.f, TEXT, ink));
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
