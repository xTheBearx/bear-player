//! Give each value a stable action and show which one is in effect.
use super::*;
use dials::Side;
use gallery::{Command, Effect};
use picture::Adjustment;

type Row = (String, Action, bool);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Rotation,
    Crop,
    Aspect,
    Background,
    Transition,
    Deinterlace,
    Inspector,
    Slideshow,
    Crossfade,
    Speed,
    Repeat,
    Buffer,
    Profile,
    Skip,
    Gap,
}

use Kind::*;

const FADES: [u8; 4] = [0, 1, 3, 5];
const BUFFERS: [usize; 4] = [64, 256, 1024, 4096];
const EFFECTS: [(&str, Effect); 4] = [
    ("None", Effect::None),
    ("Fade", Effect::Fade),
    ("Dissolve", Effect::Dissolve),
    ("Random", Effect::Random),
];

pub(super) struct List {
    kind: Kind,
    name: &'static str,
    at: usize,
    values: Vec<String>,
}

impl List {
    pub(super) fn new(
        kind: Kind,
        name: &'static str,
        at: usize,
        values: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            kind,
            name,
            at,
            values: values.into_iter().map(Into::into).collect(),
        }
    }

    pub(super) fn parent(self) -> Row {
        let value = &self.values[self.at];
        let key = match self.kind {
            Deinterlace => "   D",
            Inspector => "   F10",
            Slideshow => "   I",
            Crossfade => "   Z",
            Speed => "   − / =",
            Repeat => "   R",
            _ => "",
        };
        let action = Action::Beside(Side::Choice(self.kind));
        (format!("{}    {value}{key}   ›", self.name), action, false)
    }

    fn speed(rate: f64) -> Self {
        let mut rates: Vec<_> = (1..=12).map(|n| f64::from(n) / 4.).collect();
        // Desktop media controls can set a rate between the menu's stops.
        let at = rates.iter().position(|&v| v == rate).unwrap_or_else(|| {
            rates.push(rate);
            rates.len() - 1
        });
        let labels = rates.into_iter().map(|v| format!("{v}×"));
        Self::new(Speed, "Playback speed", at, labels)
    }

    fn available(&self, p: &Player, index: usize) -> bool {
        if index >= self.values.len() {
            return false;
        }
        match (self.kind, index) {
            (Skip, 1) => p.media.as_ref().is_some_and(|m| m.source.audio),
            (Skip, 2) => p.media.as_ref().is_some_and(|m| m.source.video),
            (Speed, _) => !p.is_still(),
            _ => true,
        }
    }
}

fn list(p: &Player, kind: Kind) -> List {
    let ui = &p.ui;
    match kind {
        Rotation | Crop | Aspect | Background => ui.picture.options(kind),
        Profile | Skip | Gap => ui.analysis.options(kind),
        Deinterlace => ui.adaptive.options(),
        Inspector => {
            let modes = ["Off", "Frame", "Motion L0 / L1", "QP grid"];
            List::new(kind, "Frame inspector", ui.inspector, modes)
        }
        Slideshow => {
            let labels = engine::SLIDE_SECONDS.map(|v| match v {
                0 => "Manual".into(),
                1 => "1 second".into(),
                _ => format!("{v} seconds"),
            });
            List::new(kind, "Slideshow", p.loader.interval, labels)
        }
        Transition => {
            let effect = ui.gallery.effect;
            let at = EFFECTS.iter().position(|e| e.1 == effect).unwrap_or(0);
            List::new(kind, "Transition", at, EFFECTS.map(|e| e.0))
        }
        _ => playback(p, kind),
    }
}

fn playback(p: &Player, kind: Kind) -> List {
    match kind {
        Speed => List::speed(p.speed),
        Repeat => {
            let index = match (p.repeat, p.ui.repeat_all) {
                (true, _) => 1,
                (false, true) => 2,
                _ => 0,
            };
            List::new(kind, "Repeat", index, ["Off", "One", "All"])
        }
        Crossfade => {
            let at = FADES.iter().position(|&s| s == p.fade).unwrap_or(0);
            let values = FADES.map(|s| format!("{s} s"));
            List::new(kind, "Crossfade", at, values)
        }
        Buffer => {
            // An unset desktop value uses the network default of 256 KiB.
            let kib = p.ui.buffer;
            let at = BUFFERS.iter().position(|&v| v == kib).unwrap_or(1);
            let labels = BUFFERS.map(|n| format!("{n} KiB"));
            List::new(kind, "Receive buffer", at, labels)
        }
        _ => unreachable!("not a playback choice"),
    }
}

pub(super) fn row(p: &Player, kind: Kind) -> Row {
    list(p, kind).parent()
}

pub(super) fn rows(p: &Player, kind: Kind) -> Vec<Row> {
    let list = list(p, kind);
    let entries = list.values.iter().enumerate();
    entries
        .filter(|(i, _)| list.available(p, *i))
        .map(|(i, name)| (name.clone(), Action::Choose(kind, i), list.at == i))
        .collect()
}

impl Player {
    pub(super) fn choose(&mut self, kind: Kind, i: usize) {
        let options = list(self, kind);
        if !options.available(self, i) {
            return;
        }
        // Selecting the current value must not restart playback or a slide.
        if kind == Buffer {
            self.ui.menu = Some(Menu::Network);
        }
        if i != options.at {
            self.apply_choice(kind, i);
        }
    }

    fn apply_choice(&mut self, kind: Kind, i: usize) {
        match kind {
            Rotation => self.repaint(Adjustment::Rotate(i)),
            Crop => self.repaint(Adjustment::Crop(i)),
            Aspect => self.repaint(Adjustment::Aspect(i)),
            Background => self.repaint(Adjustment::Background(i)),
            Deinterlace => {
                self.ui.adaptive.select(i);
                self.ui.picture.reset_frame();
                self.ui.generation = self.ui.generation.wrapping_add(1);
            }
            Inspector => self.ui.inspector = i,
            Transition => self.gallery_action(Command::Choose(EFFECTS[i].1)),
            Slideshow => self.set_interval(i),
            _ => self.choose_playback(kind, i),
        }
    }

    fn choose_playback(&mut self, kind: Kind, i: usize) {
        match kind {
            Profile | Skip | Gap => self.ui.analysis.choose(kind, i),
            Buffer => {
                self.ui.buffer = BUFFERS[i];
                bear_player::network::set_buffer(self.ui.buffer);
            }
            Repeat => {
                self.repeat = i == 1;
                self.ui.repeat_all = i == 2;
            }
            Speed => {
                self.speed = (i + 1) as f64 / 4.;
                self.seek_quietly();
            }
            Crossfade => {
                self.fade = FADES[i];
                self.seek_quietly();
            }
            _ => unreachable!("not a playback choice"),
        }
    }
}

#[test]
fn external_speed_keeps_an_exact_checkmark() {
    for rate in [0.25, 1., 1.125, 3.] {
        let list = List::speed(rate);
        let label = format!("{rate}×");
        assert_eq!(list.values[list.at], label);
        assert_eq!(list.values.iter().filter(|&s| s == &label).count(), 1);
        assert!(list.parent().0.contains(&label));
    }
}

#[cfg(test)]
fn round_trip(p: &mut Player, kind: Kind) {
    let start = list(p, kind).at;
    let parent = row(p, kind).1;
    assert!(matches!(parent, Action::Beside(Side::Choice(k)) if k == kind));
    for (label, action, _) in rows(p, kind).into_iter().rev() {
        let Action::Choose(k, index) = action else {
            panic!("missing direct value for {label}");
        };
        assert_eq!(k, kind);
        p.choose(kind, index);
        let generation = p.ui.generation;
        p.choose(kind, index);
        p.choose(kind, usize::MAX);
        assert_eq!(p.ui.generation, generation);
        let options = rows(p, kind);
        let mut checked = options.iter().filter(|r| r.2);
        assert_eq!(checked.next().unwrap().0, label, "{kind:?}");
        assert!(checked.next().is_none());
        assert!(row(p, kind).0.contains(&label));
    }
    p.choose(kind, start);
    assert_eq!(list(p, kind).at, start);
}

#[cfg(test)]
pub(super) fn exercise(p: &mut Player) {
    let menu = p.ui.menu;
    let picture = [Rotation, Crop, Aspect, Background, Inspector, Deinterlace];
    let play = [Transition, Slideshow, Crossfade, Speed, Repeat];
    let timeline = [Profile, Skip, Gap];
    for kind in picture.into_iter().chain(play).chain(timeline) {
        round_trip(p, kind);
    }
    let append = p.ui.append;
    p.ui.append = true;
    p.ui.url = "https://example.invalid/clip".into();
    round_trip(p, Buffer);
    assert_eq!(p.ui.menu, Some(Menu::Network));
    assert!(p.ui.append);
    assert_eq!(p.ui.url, "https://example.invalid/clip");
    p.ui.url.clear();
    p.ui.append = append;
    p.ui.menu = menu;
}
