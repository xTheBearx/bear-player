//! Animate only a deliberate pointer choice. All other changes snap.
use super::*;
use look::tokens::SLIDE;

#[derive(Default)]
pub(in crate::desktop) struct Pill {
    from: f32,
    to: Option<usize>,
    since: Option<Instant>,
}

impl Pill {
    pub fn aim(&mut self, to: usize) {
        if self.to != Some(to) || look::reduced_motion() {
            self.since = None;
            self.to = Some(to);
        }
    }

    fn click(&mut self, to: usize, now: Instant, reduced: bool) {
        if self.to == Some(to) {
            return;
        }
        self.from = self.position(now);
        self.since = (self.to.is_some() && !reduced).then_some(now);
        self.to = Some(to);
    }

    pub fn chosen(&self) -> usize {
        self.to.unwrap_or_default()
    }

    pub fn at(&self) -> f32 {
        self.position(Instant::now())
    }

    fn position(&self, now: Instant) -> f32 {
        let to = self.chosen() as f32;
        let Some(start) = self.since else {
            return to;
        };
        let elapsed = now.saturating_duration_since(start);
        let t = (elapsed.as_secs_f32() / SLIDE.as_secs_f32()).min(1.);
        to + (self.from - to) * (1. - t).powi(3)
    }
}

impl Desktop {
    pub(in crate::desktop) fn animate_choice(&mut self, action: Action) {
        use captions::Edit;
        use preferences::{Change::Pick, Choice::Scheme};
        let (pill, target) = match action {
            Action::View(layout) => (&mut self.pills[0], layout as usize),
            Action::Sound(Control::Bands(fine)) => (&mut self.pills[1], fine as usize),
            Action::Sound(Control::Dynamics(n)) => (&mut self.pills[2], n),
            Action::Group(i) => (&mut self.pills[3], i),
            Action::Preference(Pick(Scheme, i)) => (&mut self.pills[4], i),
            Action::Edit(Edit::Pick(field, i)) if !field.dropdown(self.sub.fonts.len()) => {
                (&mut self.caption_pills[field as usize], i)
            }
            _ => return,
        };
        pill.click(target, Instant::now(), look::reduced_motion());
    }
}

#[test]
fn pointer_motion_can_be_interrupted_and_other_changes_snap() {
    let mut p = Pill::default();
    let first = Instant::now();
    let mid = first + SLIDE / 2;
    p.aim(2);
    assert_eq!(p.position(first), 2.);
    p.click(0, first, false);
    assert_eq!(p.position(first), 2.);
    assert_eq!(p.position(mid), 0.25);
    assert_eq!(p.position(first + SLIDE), 0.);
    p.click(1, mid, false);
    assert_eq!(p.position(mid), 0.25);
    p.aim(2);
    assert_eq!(p.position(mid), 2.);
    p.click(0, first, true);
    assert_eq!(p.position(first), 0.);
    p.click(2, mid, true);
    assert_eq!(p.position(mid), 2.);
}
