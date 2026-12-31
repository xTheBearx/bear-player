// Sliders and switches of the menus: what they stand for, and how the mouse,
// the wheel and the keys move them.
use super::*;
use dsp::Control;
use picture::Adjustment;
/// Place of a frequency across the line of the equalizer, from 0 to 1. The ear
/// hears equal steps where the frequency doubles.
pub fn across(hz: f32) -> f32 {
    (hz / 20.).ln() / 1000f32.ln()
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dial {
    Interval,
    Tone(usize),
    Zoom,
    Bass,
    Treble,
    Delay,
    Band(usize),
}
pub struct Level {
    pub value: i32,
    /// Ends of the track.
    pub low: i32,
    pub high: i32,
    /// Where it stands at first.
    pub zero: i32,
    step: i32,
    /// Keys and the wheel go this far.
    limit: i32,
}
impl Level {
    /// Place on the track, from 0 to 1.
    pub fn part(&self, v: i32) -> f32 {
        ((v - self.low) as f32 / (self.high - self.low).max(1) as f32).clamp(0., 1.)
    }
}
/// What the mouse holds.
#[derive(Clone, Copy)]
pub enum Held {
    Slider {
        dial: Dial,
        start: i32,
        length: i32,
    },
    /// The line of the equalizer, drawn up to this place.
    Line {
        plot: Rect,
        last: (i32, i32),
    },
}
/// The chosen place of a switch, which slides to the next one.
#[derive(Default)]
pub struct Pill {
    from: f32,
    to: Option<usize>,
    since: Option<Instant>,
}
impl Pill {
    pub fn aim(&mut self, to: usize) {
        if self.to == Some(to) {
            return;
        }
        if self.to.is_some() {
            self.from = self.at();
            self.since = Some(Instant::now())
        }
        self.to = Some(to)
    }
    pub fn chosen(&self) -> usize {
        self.to.unwrap_or_default()
    }
    pub fn at(&self) -> f32 {
        let to = self.chosen() as f32;
        let part = self
            .since
            .map_or(1., |t| (t.elapsed().as_secs_f32() / 0.15).min(1.));
        to + (self.from - to) * (1. - part).powi(3)
    }
}
/// Menus beside the File menu and the menu of the queue.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    From,
    This,
    Lists,
    Sort,
    Saved,
    Marks,
}
/// The open one, and the one that the mouse asks for.
#[derive(Default)]
pub struct Beside {
    pub open: Option<Side>,
    wanted: Option<(Option<Side>, Instant)>,
    /// Places of the menu and of the one beside it as last drawn.
    pub areas: Option<(Rect, Option<Rect>)>,
}
impl Beside {
    /// The way to an open menu leads over other rows, so those have to wait.
    fn point(&mut self, mouse: (i32, i32), row: Option<Side>, now: Instant) {
        let Some((menu, beside)) = self.areas else {
            return;
        };
        if beside.is_some_and(|r| r.contains_point(mouse))
            || !menu.contains_point(mouse)
            || row == self.open
        {
            self.wanted = None
        } else if self.open.is_none() {
            self.open = row
        } else {
            match self.wanted {
                Some((wanted, since)) if wanted == row => {
                    if now.duration_since(since) > Duration::from_millis(250) {
                        self.open = row;
                        self.wanted = None
                    }
                }
                _ => self.wanted = Some((row, now)),
            }
        }
    }
}
impl Player {
    pub(super) fn level(&self, dial: Dial) -> Level {
        let level = |value, low, high, zero, step| Level {
            value,
            low,
            high,
            zero,
            step,
            limit: high,
        };
        let pic = &self.ui.picture;
        let db = |v: i8| level(v as i32, -12, 12, 0, 1);
        match dial {
            Dial::Interval => {
                let end = engine::SLIDE_SECONDS.len() as i32 - 1;
                level(self.loader.interval as i32, 0, end, 0, 1)
            }
            Dial::Tone(i) => level(pic.tone(i), -10, 10, 0, 1),
            Dial::Zoom => level(pic.zoom(), 100, pic.zoom_limit(), 100, 25),
            Dial::Bass => db(self.sound.bass),
            Dial::Treble => db(self.sound.treble),
            Dial::Band(i) => db(self.sound.band(i)),
            // Few films need more than a second, but some do.
            Dial::Delay => Level {
                limit: 5000,
                ..level(self.sound.delay, -1000, 1000, 0, 50)
            },
        }
    }
    fn turn(&mut self, dial: Dial, value: i32) {
        let old = self.level(dial);
        let low = if old.low < 0 { -old.limit } else { old.low };
        let value = value.clamp(low, old.limit);
        if value == old.value {
            return;
        }
        match dial {
            Dial::Interval => self.set_interval(value as usize),
            Dial::Tone(i) => self.repaint(Adjustment::Tone(i, value)),
            Dial::Zoom => self.repaint(Adjustment::Zoom(value)),
            Dial::Bass => self.retune(Control::Bass(value as i8)),
            Dial::Treble => self.retune(Control::Treble(value as i8)),
            Dial::Band(i) => self.retune(Control::Gain(i, value as i8)),
            Dial::Delay => self.retune(Control::Delay(value)),
        }
    }
    pub(super) fn repaint(&mut self, a: Adjustment) {
        self.ui.picture.adjust(a);
        self.ui.generation = self.ui.generation.wrapping_add(1)
    }
    /// Retune without interrupting the eighth of a second already queued.
    pub(super) fn retune(&mut self, control: Control) {
        if let Control::Bands(fine) = control
            && fine != self.sound.fine
        {
            // Stay near the same frequency.
            let i = self.band();
            self.ui.band = Some(if fine { 3 * i + 2 } else { (i.max(1) - 1) / 3 })
        }
        self.sound.adjust(control);
        self.sound.tune(self.audio.spec().freq as f32);
        if self.ui.held.is_none() {
            self.shift_sound()
        }
    }
    /// Another delay needs other parts of the file.
    fn shift_sound(&mut self) {
        if self
            .media
            .as_ref()
            .is_some_and(|m| !m.live && m.delay != self.sound.delay)
        {
            self.seek(self.pos)
        }
    }
    /// The band that the keys move, 1 kHz at first.
    pub(super) fn band(&self) -> usize {
        let first = if self.sound.fine { 17 } else { 5 };
        self.ui.band.unwrap_or(first).min(self.sound.bands() - 1)
    }
    fn focus(&mut self, dial: Dial) {
        self.ui.focus = Some(dial);
        if let Dial::Band(i) = dial {
            self.ui.band = Some(i)
        }
    }
    /// The band that is closest to a place on the screen.
    fn nearest(&self, plot: Rect, x: i32) -> usize {
        let part = (x - plot.x()) as f32 / plot.width() as f32;
        let far = |i: &usize| (across(self.sound.frequency(*i)) - part).abs();
        let all = 0..self.sound.bands();
        all.min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(0)
    }
    /// The place of the line on the screen.
    fn plot(&self) -> Option<Rect> {
        let mut all = self.ui.buttons.iter();
        let (r, _) = all.find(|(_, a)| matches!(a, Action::Line))?;
        let (w, h) = r.size();
        Some(Rect::new(r.x() + 8, r.y() + 8, w - 16, h - 16))
    }
    /// Take hold of a slider. A second press puts it back.
    pub(super) fn grab(&mut self, dial: Dial, (x, y): (i32, i32), again: bool) {
        let mut all = self.ui.buttons.iter().rev();
        let area = all.find(|(_, a)| matches!(a, Action::Slide(d) if *d == dial));
        let Some(&(r, _)) = area else { return };
        self.focus(dial);
        if again {
            self.turn(dial, self.level(dial).zero);
            return;
        }
        self.ui.held = Some(Held::Slider {
            dial,
            start: r.x() + 8,
            length: r.width() as i32 - 16,
        });
        self.pull(x, y)
    }
    /// Take hold of the line. A second press puts the point back.
    pub(super) fn grab_line(&mut self, (x, y): (i32, i32), again: bool) {
        let Some(plot) = self.plot() else { return };
        let band = self.nearest(plot, x);
        self.focus(Dial::Band(band));
        if again {
            self.turn(Dial::Band(band), 0);
            return;
        }
        self.ui.held = Some(Held::Line { plot, last: (x, y) });
        self.pull(x, y)
    }
    pub(super) fn pull(&mut self, x: i32, y: i32) {
        match self.ui.held {
            Some(Held::Slider {
                dial,
                start,
                length,
            }) => {
                let level = self.level(dial);
                let part = ((x - start) as f32 / length.max(1) as f32).clamp(0., 1.);
                let steps = part * (level.high - level.low) as f32 / level.step as f32;
                self.turn(dial, level.low + steps.round() as i32 * level.step)
            }
            Some(Held::Line { plot, last }) => self.draw_line(plot, last, (x, y)),
            None => (),
        }
    }
    /// Points of the line follow the mouse, also those that it jumped over.
    fn draw_line(&mut self, plot: Rect, last: (i32, i32), (x, y): (i32, i32)) {
        let place = |i: usize| across(self.sound.frequency(i)) * plot.width() as f32;
        let spots = (0..self.sound.bands()).map(place).collect::<Vec<_>>();
        let gain = |y: f32| {
            let part = (y - plot.y() as f32) / plot.height() as f32;
            (12. - 24. * part).round() as i32
        };
        let old = self.band();
        let (from, to) = ((last.0 - plot.x()) as f32, (x - plot.x()) as f32);
        // A hand does not move straight up, so a point is not left at once.
        let gap = spots[1] - spots[0];
        let new = if (spots[old] - to).abs() < 0.8 * gap {
            old
        } else {
            self.nearest(plot, x)
        };
        for (i, &at) in spots.iter().enumerate() {
            if i != old && i != new && (from.min(to)..=from.max(to)).contains(&at) {
                let part = (at - from) / (to - from);
                let y = last.1 as f32 + (y - last.1) as f32 * part;
                self.turn(Dial::Band(i), gain(y))
            }
        }
        self.focus(Dial::Band(new));
        self.turn(Dial::Band(new), gain(y as f32));
        self.ui.held = Some(Held::Line { plot, last: (x, y) })
    }
    pub(super) fn release(&mut self) {
        self.ui.picture.release_photo();
        if let Some(Held::Slider { dial, .. }) = self.ui.held.take()
            && dial == Dial::Delay
        {
            self.shift_sound()
        }
    }
    pub(super) fn nudge(&mut self, dial: Dial, steps: i32) {
        let level = self.level(dial);
        self.turn(dial, level.value + steps * level.step)
    }
    /// Scroll long menus instead of changing their sliders.
    pub(super) fn roll(&mut self, y: i32) -> bool {
        let sound = self.ui.menu == Some(Menu::Sound);
        let dial = match self.hit(self.ui.mouse.0, self.ui.mouse.1) {
            Some(Action::Slide(dial)) if sound || !self.ui.long => dial,
            Some(Action::Line) => match self.plot() {
                Some(plot) => Dial::Band(self.nearest(plot, self.ui.mouse.0)),
                None => return true,
            },
            _ => return sound,
        };
        self.focus(dial);
        self.nudge(dial, y);
        true
    }
    /// Keys for the sliders of the open menu. Returns whether it was used.
    pub(super) fn dial_key(&mut self, k: K, back: bool) -> bool {
        use Dial::{Band, Bass, Delay, Tone, Treble, Zoom};
        // The equalizer line is one stop. Arrows move between bands.
        let all = match self.ui.menu {
            None if self.is_still() => return self.interval_key(k),
            Some(Menu::Video) => vec![Zoom, Tone(0), Tone(1), Tone(2), Tone(3)],
            Some(Menu::Sound) => vec![Bass, Treble, Delay, Band(self.band())],
            _ => return false,
        };
        let next = match (k, self.ui.focus) {
            (K::Tab, focus) => {
                let place = focus.and_then(|d| all.iter().position(|v| *v == d));
                let n = all.len();
                match place {
                    Some(i) if back => all[(i + n - 1) % n],
                    Some(i) => all[(i + 1) % n],
                    None if back => all[n - 1],
                    None => all[0],
                }
            }
            (K::Left, Some(Dial::Band(i))) => Dial::Band(i.saturating_sub(1)),
            (K::Right, Some(Dial::Band(i))) => Dial::Band((i + 1).min(self.sound.bands() - 1)),
            (K::Left | K::Down, Some(dial)) => {
                self.nudge(dial, -1);
                dial
            }
            (K::Right | K::Up, Some(dial)) => {
                self.nudge(dial, 1);
                dial
            }
            _ => return false,
        };
        self.focus(next);
        self.ui.reveal = true;
        true
    }
    /// Levels are measured only while they are shown.
    pub(super) fn listen(&mut self, now: Instant) {
        let on = self.ui.menu == Some(Menu::Sound);
        self.sound.ear.listen(on);
        if !on {
            (self.ui.heard, self.ui.told) = (None, None);
            return;
        }
        if let Some(last) = self.ui.heard.replace(now) {
            self.sound.ear.fall((now - last).as_secs_f32())
        }
        // Numbers that change with every picture cannot be read.
        let late = |t: Instant| now - t > Duration::from_millis(250);
        if self.ui.told.is_none_or(|v| late(v.0)) {
            let levels = std::array::from_fn(|i| self.sound.ear.level(i));
            self.ui.told = Some((now, levels))
        }
    }
    /// Open and close the menus beside another menu.
    pub(super) fn point(&mut self, now: Instant) {
        if !matches!(self.ui.menu, Some(Menu::Files | Menu::Library)) {
            self.ui.beside = Beside::default();
            return;
        }
        let mouse = self.ui.mouse;
        let row = match self.hit(mouse.0, mouse.1) {
            Some(Action::Beside(side)) => Some(side),
            _ => None,
        };
        self.ui.beside.point(mouse, row, now)
    }
}
#[test]
fn side_menus_wait_for_the_mouse() {
    let mut b = Beside {
        areas: Some((Rect::new(0, 0, 100, 100), Some(Rect::new(100, 0, 100, 100)))),
        ..Beside::default()
    };
    let t = Instant::now();
    let later = |ms| t + Duration::from_millis(ms);
    b.point((10, 10), Some(Side::This), t);
    assert_eq!(b.open, Some(Side::This));
    // Over another row on the way to the open menu.
    b.point((50, 40), Some(Side::Lists), t);
    b.point((60, 40), Some(Side::Lists), later(100));
    b.point((120, 40), None, later(150));
    b.point((130, 40), None, later(900));
    assert_eq!(b.open, Some(Side::This));
    b.point((50, 40), Some(Side::Lists), later(1000));
    b.point((50, 40), Some(Side::Lists), later(1300));
    assert_eq!(b.open, Some(Side::Lists));
    b.point((50, 90), None, later(1400));
    b.point((50, 90), None, later(1700));
    assert_eq!(b.open, None);
}
#[test]
fn pill_slides_from_where_it_is() {
    let mut p = Pill::default();
    p.aim(2);
    assert_eq!((p.chosen(), p.at()), (2, 2.));
    p.aim(0);
    assert!(p.at() > 0.5);
    p.since = p.since.map(|t| t - Duration::from_secs(1));
    assert_eq!(p.at(), 0.);
}
/// Menus, switches and sliders in a window, as a person uses them.
#[cfg(test)]
pub fn exercise(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    let draw = |p: &mut Player, c: &mut WindowCanvas| view::draw(c, font, p).unwrap();
    let area = |p: &Player, dial: Dial| {
        let all = p.ui.buttons.iter().rev();
        let mut all = all.filter(|(_, a)| matches!(a, Action::Slide(d) if *d == dial));
        all.next().map(|v| v.0)
    };
    // Every menu beside the File menu keeps it open until something is chosen.
    p.action(Action::Menu(Menu::Files), c).unwrap();
    for (side, rows) in [(Side::From, 2), (Side::This, 6), (Side::Lists, 5)] {
        draw(p, c);
        let row =
            p.ui.buttons
                .iter()
                .find(|b| matches!(b.1, Action::Beside(s) if s == side));
        let at = row.unwrap().0.center();
        p.action(p.hit(at.x, at.y).unwrap(), c).unwrap();
        draw(p, c);
        assert!(p.ui.menu == Some(Menu::Files) && p.ui.beside.open == Some(side));
        let beside = p.ui.beside.areas.unwrap().1.unwrap();
        assert!(beside.bottom() <= 580);
        let inside = |r: &Rect| beside.contains_rect(*r) && *r != beside;
        assert_eq!(p.ui.buttons.iter().filter(|b| inside(&b.0)).count(), rows);
    }
    p.action(Action::Hide, c).unwrap();
    p.point(Instant::now());
    assert!(p.ui.beside.open.is_none());
    // The picture.
    p.action(Action::Menu(Menu::Video), c).unwrap();
    draw(p, c);
    assert!(p.dial_key(K::Tab, true));
    draw(p, c);
    let r = area(p, Dial::Tone(3)).unwrap();
    p.grab(Dial::Tone(3), (r.right() - 8, r.center().y), false);
    assert_eq!(p.ui.picture.tone(3), 10);
    p.pull(r.x() - 90, 0);
    assert_eq!(p.ui.picture.tone(3), -10);
    p.release();
    p.pull(r.right(), 0);
    assert_eq!(p.ui.picture.tone(3), -10);
    assert!(p.dial_key(K::Right, false));
    assert_eq!(p.ui.picture.tone(3), -9);
    p.grab(Dial::Tone(3), (r.x(), r.center().y), true);
    assert_eq!(p.ui.picture.tone(3), 0);
    p.turn(Dial::Zoom, 400);
    assert_eq!(p.ui.picture.zoom(), 200);
    p.action(Action::Adjust(Adjustment::Reset), c).unwrap();
    assert!(p.ui.menu == Some(Menu::Video) && p.ui.picture.aligned());
    // The sound, in a window as low as it gets.
    let size = c.window().size();
    c.window_mut().set_size(860, 480).unwrap();
    p.action(Action::Menu(Menu::Sound), c).unwrap();
    assert!(p.ui.focus.is_none());
    draw(p, c);
    assert!(p.ui.buttons[1..].iter().all(|b| b.0.bottom() <= 480));
    let r = area(p, Dial::Delay).unwrap();
    let wait = p.media.as_ref().unwrap().delay;
    p.grab(Dial::Delay, (r.right() - 8, r.center().y), false);
    assert_eq!(
        (p.sound.delay, p.media.as_ref().unwrap().delay),
        (1000, wait)
    );
    p.release();
    assert_eq!(p.media.as_ref().unwrap().delay, 1000);
    assert!(p.dial_key(K::Right, false));
    assert_eq!(p.sound.delay, 1050);
    p.ui.mouse = (r.center().x, r.center().y);
    assert!(p.roll(-1));
    assert_eq!(p.sound.delay, 1000);

    equalizer(p, c, font);
    c.window_mut().set_size(size.0, size.1).unwrap();
    p.wait_ready()
}

#[cfg(test)]
fn equalizer(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    let draw = |p: &mut Player, c: &mut WindowCanvas| view::draw(c, font, p).unwrap();
    // The line has a point for every band, wherever the mouse comes from.
    for fine in [false, true] {
        p.action(Action::Sound(Control::Bands(fine)), c).unwrap();
        draw(p, c);
        let plot = p.plot().unwrap();
        for i in 0..p.sound.bands() {
            let x = plot.x() + (across(p.sound.frequency(i)) * plot.width() as f32) as i32;
            assert!(matches!(p.hit(x, plot.y()), Some(Action::Line)));
            p.grab_line((x, plot.y()), false);
            p.release();
            assert_eq!((p.band(), p.sound.band(i)), (i, 12));
            p.grab_line((x, plot.y()), true);
            assert_eq!(p.sound.band(i), 0);
        }
        // One quick move from one end to the other draws a straight line.
        p.grab_line((plot.x(), plot.bottom()), false);
        p.pull(plot.right(), plot.y());
        p.release();
        let all = (0..p.sound.bands()).map(|i| p.sound.band(i) as f32);
        for (i, v) in all.enumerate() {
            let want = 24. * across(p.sound.frequency(i)) - 12.;
            let end = i == 0 || i + 1 == p.sound.bands();
            assert!(end || (v - want).abs() <= 1., "{i} {v} {want}");
        }
        draw(p, c);
    }
    // The sound stands behind the line while the panel is open, and is gone a
    // moment after it stops.
    let now = Instant::now();
    p.listen(now);
    let rate = p.audio.spec().freq as f32;
    for i in 0..20000 {
        let v = (std::f32::consts::TAU * (1000. * i as f32 / rate).fract()).sin();
        p.sound.process(crate::dsp::Now::stereo([v * 0.1; 2]), rate);
    }
    let level = p.sound.ear.level(17);
    assert!((level + 20.).abs() < 1., "{level}");
    p.listen(now + Duration::from_millis(300));
    draw(p, c);
    assert!(p.ui.told.unwrap().1[17] < level);
    p.listen(now + Duration::from_secs(3));
    assert!(p.sound.ear.quiet());
    draw(p, c);
    let playing = p.playing;
    c.window_mut().set_size(1100, 680).unwrap();
    for full in [false, true] {
        p.ui.full = full;
        draw(p, c);
        let all = p.ui.buttons.iter();
        let mut all = all.filter(|b| matches!(b.1, Action::Key(K::Space)));
        let at = all.next().unwrap().0.center();
        p.action(p.hit(at.x, at.y).unwrap(), c).unwrap();
        assert!(p.playing != playing || full);
        assert!(p.ui.menu == Some(Menu::Sound))
    }
    assert_eq!(p.playing, playing);
    p.ui.full = false;
    c.window_mut().set_size(860, 480).unwrap();
    draw(p, c);
    // It stays near the same frequency.
    assert_eq!(p.sound.frequency(p.band()), 20000.);
    p.action(Action::Sound(Control::Bands(false)), c).unwrap();
    assert_eq!(p.sound.frequency(p.band()), 16000.);
    p.action(Action::Sound(Control::Bands(true)), c).unwrap();
    assert_eq!(p.sound.frequency(p.band()), 16000.);
    p.ui.focus = Some(Dial::Delay);
    assert!(p.dial_key(K::Tab, false) && p.dial_key(K::Left, false));
    assert_eq!(p.sound.frequency(p.band()), 12500.);
    let before = p.sound.band(p.band());
    assert!(p.dial_key(K::Down, false));
    assert_eq!(p.sound.band(p.band()), before - 1);
    assert!(p.dial_key(K::Tab, false));
    assert_eq!(p.ui.focus, Some(Dial::Bass));
    p.action(Action::Sound(Control::Reset), c).unwrap();
    draw(p, c);
    assert_eq!((p.sound.bands(), p.sound.delay), (10, 0));
    assert_eq!(p.media.as_ref().unwrap().delay, 0);
    let at = p.plot().unwrap();
    assert!(matches!(p.hit(at.x(), at.y() - 40), Some(Action::Keep)));
    p.action(Action::Hide, c).unwrap();
    assert!(p.ui.menu.is_none() && p.ui.focus.is_none());
    p.listen(Instant::now());
    assert!(!p.sound.ear.on);
    p.ui.mouse = (0, 0);
}
