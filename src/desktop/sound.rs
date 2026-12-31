//! Audition audio changes during playback and roll them back on dismissal.

use super::*;
use dsp::settings::Profile;

pub(super) struct Snapshot {
    profile: Profile,
    band: Option<usize>,
}

impl Player {
    pub(super) fn begin_sound(&mut self) {
        if self.ui.audition.is_none() {
            self.ui.audition = Some(Snapshot {
                profile: self.sound.profile(),
                band: self.ui.band,
            });
        }
    }

    pub(super) fn finish_sound(&mut self, apply: bool) {
        let Some(saved) = self.ui.audition.take() else {
            return;
        };
        // An Escape or Enter can arrive while the delay slider is still
        // held. Only seek after resolving which delay to use.
        self.ui.held = None;
        if !apply {
            self.ui.band = saved.band;
            let rate = self.audio.spec().freq as f32;
            self.sound.restore_profile(saved.profile, rate);
        }
        self.shift_sound();
    }
}

#[cfg(test)]
pub(super) fn exercise(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    use dsp::Control::{Bass, Reset};
    let original = p.sound.profile();
    let open = Action::Menu(Menu::Sound);
    let bass = if p.sound.bass == 4 { -4 } else { 4 };
    p.action(open, c).unwrap();
    p.action(Action::Sound(Bass(bass)), c).unwrap();
    assert_eq!(p.sound.bass, bass);
    press(p, c, font, false);
    assert_eq!(p.sound.profile(), original);
    p.action(open, c).unwrap();
    p.action(Action::Sound(Bass(bass)), c).unwrap();
    press(p, c, font, true);
    assert_eq!(p.sound.bass, bass);
    p.action(open, c).unwrap();
    p.action(Action::Sound(Reset), c).unwrap();
    assert_eq!(p.sound.bass, 0);
    cancel_drag(p, c, font);
    assert_eq!(p.sound.bass, bass);
    assert!(p.ui.audition.is_none());
    p.sound
        .restore_profile(original, p.audio.spec().freq as f32);
}

#[cfg(test)]
fn press(p: &mut Player, c: &mut WindowCanvas, font: &Font, apply: bool) {
    view::draw(c, font, p).unwrap();
    let mut choices = p.ui.buttons.iter().rev();
    let want = |a| matches!(a, Action::FinishSound(value) if value == apply);
    let (area, _) = choices.find(|b| want(b.1)).expect("footer button");
    let at = area.center();
    let hit = p.hit(at.x, at.y).unwrap();
    assert!(matches!(hit, Action::FinishSound(value) if value == apply));
    p.action(hit, c).unwrap();
    assert!(p.ui.menu.is_none() && p.ui.audition.is_none());
}

#[cfg(test)]
fn cancel_drag(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    use dials::Dial::Delay;
    view::draw(c, font, p).unwrap();
    let buttons = &p.ui.buttons;
    let slider = buttons.iter().find(|b| matches!(b.1, Action::Slide(Delay)));
    let area = slider.expect("delay").0;
    let before = p.media.as_ref().map(|m| m.delay);
    p.grab(Delay, (area.right() - 8, area.center().y), false);
    assert_eq!(p.sound.delay, 1000);
    p.action(Action::Hide, c).unwrap();
    assert!(p.ui.held.is_none());
    assert_eq!(p.media.as_ref().map(|m| m.delay), before);
}
