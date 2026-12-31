//! Draw the still-image interval in place of the playback timeline.

use super::*;
use engine::SLIDE_SECONDS;

/// Left edge, usable width and top of the input track.
type Track = (i32, i32, i32);

pub(super) fn instructions(p: &Player) -> String {
    let text = status(p);
    if p.is_still() && p.loader.interval == 0 && text == "Paused" {
        "Use Previous or Next to change pictures".into()
    } else {
        text
    }
}

impl Bar<'_> {
    pub(super) fn still_controls(
        &mut self,
        buttons_end: i32,
        bottom: i32,
        w: i32,
        p: &Player,
    ) -> Track {
        let count = format!("{} of {}", p.idx + 1, p.list.len());
        let at = (buttons_end + 12, bottom + 66);
        let color = self.theme.ink;
        label(
            self.c,
            &count,
            (at, w - buttons_end - 68),
            (self.f, 14., color),
        );
        let y = bottom + 37;
        look::line(self.c, (0, y), (w, y), self.theme.edge);
        self.interval((0, bottom + 4, w), p)
    }

    pub(super) fn floating_track(&mut self, p: &Player, bar: Rect) -> Track {
        let (x, y, width) = (bar.x(), bar.y(), bar.width() as i32);
        if p.is_still() {
            return self.interval((x, y + 6, width), p);
        }
        let (f, ink) = (self.f, self.theme.ink);
        let (now, end) = time(p);
        let n = measure(f, &end, 13.);
        let side = measure(f, &now, 13.).max(n) + 30;
        let right = x + width - 18 - n;
        label(self.c, &now, ((x + 18, y + 26), side), (f, 13., ink));
        label(self.c, &end, ((right, y + 26), n + 4), (f, 13., ink));
        let track = (x + side, width - 2 * side, y + 6);
        self.position(track, p);
        self.volume(x + 12, y + 60, 92, p);
        self.captions(rect(x + width - 168, y + 42, 36, 36), p);
        track
    }

    /// Return the same endpoints that mouse and keyboard input use.
    fn interval(&mut self, row: (i32, i32, i32), p: &Player) -> Track {
        let (x, top, width) = row;
        let (start, end) = self.slider_title(row, p);
        let left = x + start;
        let width = (width - start - end).max(1);
        let track = rect(left - 8, top, width + 16, 28);
        self.buttons.push((track, Action::Interval));
        // The end labels extend past the thumb at both extremes.
        let labels = rect(left - 24, top + 14, width + 48, 14);
        self.buttons.push((labels, Action::Interval));
        if p.ui.focus == Some(dials::Dial::Interval) {
            let outline = rect(left - 26, top - 2, width + 52, 32);
            look::frame(self.c, outline, self.theme.accent);
        }
        self.interval_marks(left, top + 9, width, p.loader.interval);
        (left, width, top)
    }

    /// Leave room for the longest value so dragging never moves the track.
    fn slider_title(&mut self, row: (i32, i32, i32), p: &Player) -> (i32, i32) {
        let (x, top, width) = row;
        let color = self.theme.ink;
        let y = top + 14;
        let mut start = 30;
        if width >= 600 {
            self.clock_icon(x + 23, y - 2);
            let at = (x + 42, y + 3);
            label(self.c, "Auto-advance", (at, 104), (self.f, 13., color));
            start = 174;
        }
        let value = p.loader.interval_label();
        let n = measure(self.f, &value, 14.);
        let at = (x + width - 18 - n, y + 3);
        label(self.c, &value, (at, n + 3), (self.f, 14., color));
        (start, 136)
    }

    fn clock_icon(&mut self, x: i32, y: i32) {
        let theme = self.theme;
        look::round(self.c, rect(x - 8, y - 8, 17, 17), 8, theme.ink);
        look::round(self.c, rect(x - 6, y - 6, 13, 13), 6, theme.chrome);
        look::line(self.c, (x, y - 4), (x, y), theme.ink);
        look::line(self.c, (x, y), (x + 3, y + 2), theme.ink);
    }

    fn interval_marks(&mut self, x: i32, y: i32, width: i32, index: usize) {
        let theme = self.theme;
        let last = SLIDE_SECONDS.len() as i32 - 1;
        let tick = |i: usize| x + (width * i as i32 + last / 2) / last;
        let at = tick(index);
        fill(self.c, rect(x, y - 1, width, 3), theme.outline);
        if at > x {
            fill(self.c, rect(x, y - 1, at - x, 3), theme.accent);
        }
        for (i, seconds) in SLIDE_SECONDS.into_iter().enumerate() {
            let pos = tick(i);
            let color = if index == i {
                theme.accent
            } else {
                theme.muted
            };
            fill(self.c, rect(pos, y - 5, 1, 11), color);
            if width >= 260 {
                let text = match seconds {
                    0 => "Manual".to_owned(),
                    n => format!("{n}s"),
                };
                let n = measure(self.f, &text, 11.);
                let spot = (pos - n / 2, y + 16);
                label(self.c, &text, (spot, n + 2), (self.f, 11., color));
            }
        }
        theme.thumb(self.c, at, y, 6);
    }
}
