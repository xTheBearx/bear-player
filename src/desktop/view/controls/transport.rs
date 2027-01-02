//! Seek and volume tracks and the fullscreen transport controls.
use super::*;
/// Track and click bounds use different insets on the seek bar.
struct Timeline {
    left: i32,
    width: i32,
    top: i32,
    duration: f64,
}
impl Timeline {
    fn place(&self, t: f64) -> i32 {
        let part = if self.duration > 0. {
            t / self.duration
        } else {
            0.
        };
        self.left + (self.width as f64 * part.clamp(0., 1.)) as i32
    }
    fn hit(&self) -> Rect {
        rect(self.left - 8, self.top, self.width + 16, 28)
    }
}

impl Bar<'_> {
    fn seek_marks(&mut self, track: &Timeline, p: &Player, y: i32) {
        let theme = self.theme;
        let duration = track.duration;
        let place = |t| track.place(t);
        if let Some(m) = p.media.as_ref().filter(|_| duration > 0.) {
            // Parts of the file that are not there.
            for &(a, z) in &m.source.missing {
                let (a, z) = (place(a), place(z).max(place(a) + 2));
                fill(self.c, rect(a, y - 4, z - a, 9), theme.chrome);
                for x in (a..z).step_by(4) {
                    fill(self.c, rect(x, y - 3, 2.min(z - x), 7), theme.warn)
                }
            }
            for (t, _) in &m.source.chapters {
                fill(self.c, rect(place(*t) - 1, y - 5, 2, 11), theme.muted)
            }
            for t in p.marks.into_iter().flatten() {
                fill(self.c, rect(place(t) - 1, y - 8, 3, 17), theme.ink)
            }
        }
    }
    /// The seek bar with missing parts, chapters and loop marks. The track is
    /// given by its left end, its width and the top of the area to click.
    pub(in crate::desktop::view) fn position(
        &mut self,
        (left, width, top): (i32, i32, i32),
        p: &Player,
    ) {
        let theme = self.theme;
        let y = top + 15;
        let duration = p.media.as_ref().map_or(0., Playback::duration);
        let track = Timeline {
            left,
            width,
            top,
            duration,
        };
        let x = track.place(p.pos);
        p.ui.analysis
            .bars(self.c, rect(left, y, width, 1), theme.edge);
        fill(self.c, rect(left, y - 1, width, 3), theme.outline);
        if x > left {
            fill(self.c, rect(left, y - 1, x - left, 3), theme.accent)
        }
        self.seek_marks(&track, p, y);
        theme.thumb(self.c, x, y, 6);
        self.buttons.push((track.hit(), Action::Seek))
    }
    /// A line that is full at the loudest volume, with a mark at 100 %.
    /// Returns where the volume is on it.
    fn loudness(&mut self, (x, y): (i32, i32), width: i32, thick: u32, p: &Player) -> i32 {
        let theme = self.theme;
        let top = y - thick as i32 / 2;
        let place = |v: f32| x + (width as f32 * v / LOUDEST).round() as i32;
        let (whole, end) = (place(1.), place(p.volume));
        let mut part = |from: i32, to: i32, color| {
            if to > from {
                fill(self.c, rect(from, top, to - from, thick as i32), color)
            }
        };
        part(x, x + width, theme.outline);
        part(x, end.min(whole), theme.accent);
        // More than is in the file.
        part(whole, end, theme.warn);
        fill(
            self.c,
            rect(whole, top - 3, 1, thick as i32 + 6),
            theme.muted,
        );
        end
    }
    /// The volume in the corner of a full screen, for a while after a change.
    pub(in crate::desktop::view) fn changed_volume(&mut self, w: i32, p: &Player) {
        let Some(r) = volume_plate(w, p) else { return };
        look::glass(self.c, r);
        let (theme, y) = (self.theme, r.center().y);
        let icon = if p.volume == 0. || p.audio.silent() {
            Icon::Muted
        } else {
            Icon::Volume
        };
        theme.icon(self.c, icon, (r.x() + 21, y), theme.ink);
        self.loudness((r.x() + 44, y), 140, 4, p);
        let text = if p.volume == 0. {
            "Muted".into()
        } else {
            format!("{:.0} %", p.volume * 100.)
        };
        let n = measure(self.f, &text, 14.);
        let x = r.right() - 16 - n;
        self.text
            .label(self.c, &text, ((x, y + 5), n + 4), (self.f, 14., theme.ink))
    }
    pub(in crate::desktop::view) fn volume(&mut self, x: i32, y: i32, width: i32, p: &Player) {
        let theme = self.theme;
        let icon = if p.volume == 0. || p.audio.silent() {
            Icon::Muted
        } else {
            Icon::Volume
        };
        self.flat(rect(x, y - 16, 32, 32), icon, Action::Key(K::M), false);
        let x = x + 38;
        let end = self.loudness((x, y), width, 3, p);
        theme.thumb(self.c, end, y, 5);
        self.buttons
            .push((rect(x - 4, y - 14, width + 8, 28), Action::Volume))
    }
    fn floating_title(&mut self, w: i32, p: &Player) {
        let (theme, ui) = (self.theme, &p.ui);
        let title = p
            .list
            .get(p.idx)
            .map_or("Bear Player".into(), |v| filename(v));
        let count = format!("{} of {}", p.idx + 1, p.list.len());
        let count = if p.list.len() > 1 { count.as_str() } else { "" };
        let more = measure(self.f, count, TEXT);
        let taken = if ui.over.is_some() { 336 } else { 0 };
        let taken = volume_plate(w, p).map_or(taken, |r| w - r.x());
        let room = w - 32 - 44 - 28 - more - taken;
        let face = crate::ui_type::mono(self.f);
        let n = measure(face, &title, 13.).min(room.max(40));
        let gap = if more > 0 { 14 } else { 0 };
        let r = rect(16, 16, 44 + n + gap + more + 16, 40);
        self.glass(r);
        let menu = Action::Menu(Menu::Main);
        self.flat(rect(18, 18, 38, 36), Icon::Menu, menu, false);
        self.text
            .label(self.c, &title, ((62, 41), n + 2), (face, 13., theme.name));
        let x = 62 + n + gap;
        self.text.label(
            self.c,
            count,
            ((x, 41), more + 4),
            (self.f, TEXT, theme.muted),
        );
    }
    fn floating_buttons(&mut self, bar: Rect, p: &Player) {
        let ui = &p.ui;
        let y = bar.y() + 60;
        let middle = bar.center().x;
        let play = if p.playing { Icon::Pause } else { Icon::Play };
        for (dx, size, icon, key) in [
            (-64, 36, Icon::Previous, K::P),
            (-22, 44, play, K::Space),
            (28, 36, Icon::Next, K::N),
        ] {
            let r = rect(middle + dx, y - size / 2, size, size);
            self.flat(r, icon, Action::Key(key), false)
        }
        let x = bar.right() - 12;
        let queue = ui.over == Some(false);
        for (dx, icon, a, active) in [
            (117, Icon::Queue, Action::ToggleQueue, queue),
            (78, Icon::Details, Action::Details, ui.over == Some(true)),
            (39, Icon::Leave, Action::Key(K::F), false),
        ] {
            self.flat(rect(x - dx, y - 18, 36, 36), icon, a, active)
        }
    }
    fn floating_status(&mut self, bar: Rect, w: i32, p: &Player) {
        let theme = self.theme;
        // Playing or paused shows on the button already.
        let status = status(p);
        let ordinary = matches!(status.as_str(), "Playing" | "Paused");
        if !ordinary && p.ui.capture.tile.is_none() {
            let n = measure(self.f, &status, TEXT).min(w - 80);
            let r = rect((w - n) / 2 - 14, bar.y() - 40, n + 28, 30);
            look::glass(self.c, r);
            let color = if notable(p) { theme.warn } else { theme.ink };
            let (x, y) = (r.x() + 14, r.y() + 19);
            self.text
                .label(self.c, &status, ((x, y), n + 4), (self.f, TEXT, color))
        }
    }
    /// Title, panel and controls over a picture that fills the screen.
    /// Return the details scroll position and active timeline endpoints.
    pub(in crate::desktop::view) fn floating(
        &mut self,
        (width, height): (i32, i32),
        p: &Player,
    ) -> (usize, (i32, i32, i32)) {
        let ui = &p.ui;
        let bar = floating_bar(width, height);
        let mut scroll = ui.scroll;
        // The panel ends above the controls.
        if let Some(facts) = ui.over {
            let room = bar.y() - 32;
            let paths = p.list.iter();
            let rows = paths.filter(|v| ui.lib.accepts(v)).count() as i32;
            let rows = rows.clamp(3, 40);
            let height = if facts { 560 } else { queue::height(rows) };
            let r = rect(width - 336, 16, 320, height.min(room));
            self.glass(r);
            if facts {
                scroll = self.details((r.x(), r.y()), (320, r.height() as i32), p)
            } else {
                self.queue((r.x(), r.y()), 319, r.bottom() - 6, p)
            }
        }
        self.floating_title(width, p);
        self.glass(bar);
        let track = self.floating_track(p, bar);
        self.floating_buttons(bar, p);
        self.floating_status(bar, width, p);
        (scroll, track)
    }
}

#[test]
fn seek_thumb_clamps_inside_the_clickable_insets() {
    let mut track = Timeline {
        left: 61,
        width: 305,
        top: 90,
        duration: 10.,
    };
    assert_eq!(track.hit(), rect(53, 90, 321, 28));
    assert_eq!(track.place(-1.), 61);
    assert_eq!(track.place(5.), 213);
    assert_eq!(track.place(11.), 366);
    track.duration = 0.;
    assert_eq!(track.place(5.), 61);
}
