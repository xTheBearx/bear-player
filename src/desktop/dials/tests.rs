//! Menu hit areas, dial focus and equalizer interactions.
use super::*;

#[test]
fn tab_focus_wraps_and_keeps_the_equalizer_a_single_stop() {
    use Dial::{Band, Bass, Delay, Treble};
    let all = [Bass, Treble, Delay, Band(4)];
    assert_eq!(next_dial(&all, None, true), Band(4));
    assert_eq!(next_dial(&all, None, false), Bass);
    assert_eq!(next_dial(&all, Some(Bass), true), Band(4));
    assert_eq!(next_dial(&all, Some(Band(4)), false), Bass);
    assert_eq!(next_dial(&all, Some(Delay), false), Band(4));
}

fn area(p: &Player, dial: Dial) -> Option<Rect> {
    let all = p.ui.buttons.iter().rev();
    let mut all = all.filter(|(_, a)| matches!(a, Action::Slide(d) if *d == dial));
    all.next().map(|v| v.0)
}

/// Menus, switches and sliders in a window, as a person uses them.
pub(in crate::desktop) fn exercise(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    file_menus(p, c, font);
    picture_sliders(p, c, font);
    sound_delay(p, c, font);
}

fn file_menus(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    // Every menu beside the File menu keeps it open until something is chosen.
    p.action(Action::Menu(Menu::Files), c).unwrap();
    for (side, rows) in [(Side::From, 2), (Side::This, 6), (Side::Lists, 5)] {
        view::draw(c, font, p).unwrap();
        let row =
            p.ui.buttons
                .iter()
                .find(|b| matches!(b.1, Action::Beside(s) if s == side));
        let at = row.unwrap().0.center();
        p.action(p.hit(at.x, at.y).unwrap(), c).unwrap();
        view::draw(c, font, p).unwrap();
        assert!(p.ui.menu == Some(Menu::Files) && p.ui.beside.open == Some(side));
        let beside = p.ui.beside.areas.unwrap().1.unwrap();
        assert!(beside.bottom() <= 580);
        let inside = |r: &Rect| beside.contains_rect(*r) && *r != beside;
        assert_eq!(p.ui.buttons.iter().filter(|b| inside(&b.0)).count(), rows);
    }
    p.action(Action::Hide, c).unwrap();
    p.point(Instant::now());
    assert!(p.ui.beside.open.is_none());
}

fn picture_sliders(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    // The picture.
    p.action(Action::Menu(Menu::Video), c).unwrap();
    view::draw(c, font, p).unwrap();
    assert!(p.dial_key(K::Tab, true));
    view::draw(c, font, p).unwrap();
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
}

fn sound_delay(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    // The sound, in a window as low as it gets.
    let size = c.window().size();
    c.window_mut().set_size(860, 480).unwrap();
    p.action(Action::Menu(Menu::Sound), c).unwrap();
    assert!(p.ui.focus.is_none());
    view::draw(c, font, p).unwrap();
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
    spectrum(p, c, font);
    playback(p, c, font);
    band_keys(p, c, font);
    c.window_mut().set_size(size.0, size.1).unwrap();
    p.wait_ready()
}

fn equalizer(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    // The line has a point for every band, wherever the mouse comes from.
    for fine in [false, true] {
        p.action(Action::Sound(Control::Bands(fine)), c).unwrap();
        view::draw(c, font, p).unwrap();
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
        view::draw(c, font, p).unwrap();
    }
}

fn spectrum(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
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
    view::draw(c, font, p).unwrap();
    assert!(p.ui.told.unwrap().1[17] < level);
    p.listen(now + Duration::from_secs(3));
    assert!(p.sound.ear.quiet());
    view::draw(c, font, p).unwrap();
}

fn playback(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    let playing = p.playing;
    c.window_mut().set_size(1100, 680).unwrap();
    for full in [false, true] {
        p.ui.full = full;
        view::draw(c, font, p).unwrap();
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
    view::draw(c, font, p).unwrap();
}

fn band_keys(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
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
    view::draw(c, font, p).unwrap();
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
