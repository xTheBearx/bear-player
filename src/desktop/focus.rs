//! Focus the controls of the visible surface and preserve main-window focus.

use super::*;
use Action as A;
use dials::Dial;
use dsp::Control;

#[derive(Default)]
pub(super) struct Focus {
    main: Option<usize>,
    overlay: Option<usize>,
    owner: Option<Menu>,
    pub consent: Option<(Instant, u64, bool)>,
}

fn same_group(a: Action, b: Action) -> bool {
    use Action::{Group, Sound, Track, View};
    use Control::{Bands, Dynamics};
    matches!(
        (a, b),
        (View(_), View(_))
            | (Group(_), Group(_))
            | (Sound(Bands(_)), Sound(Bands(_)))
            | (Sound(Dynamics(_)), Sound(Dynamics(_)))
            | (Track(_), Track(_))
    )
}

fn is_backdrop(r: Rect, a: Action) -> bool {
    let dismiss = matches!(a, A::Hide | A::CancelDecoder(_) | A::Keep);
    dismiss && r.height() > 100 && r.width() > 600
}

pub(super) fn adjustable(a: Action) -> bool {
    matches!(a, A::Volume | A::Seek | A::Interval | A::Slide(_) | A::Line)
}

impl Desktop {
    fn primary(&self, a: Action) -> bool {
        match a {
            Action::View(v) => self.layout == v,
            Action::Group(i) => self.defaults.group == i,
            Action::Sound(Control::Bands(fine)) => {
                let set = self.pills[1].chosen();
                set == usize::from(fine)
            }
            Action::Sound(Control::Dynamics(i)) => self.pills[2].chosen() == i,
            _ => true,
        }
    }

    pub(super) fn focusable(&self) -> impl Iterator<Item = usize> + '_ {
        let skip = if self.menu.is_some() {
            self.buttons
                .iter()
                .rposition(|(r, a)| is_backdrop(*r, *a))
                .map_or(0, |i| i + 1)
        } else {
            0
        };
        self.buttons
            .iter()
            .enumerate()
            .skip(skip)
            .filter_map(|(i, (r, a))| {
                let excluded = match a {
                    Action::Keep | Action::Scroll(..) => true,
                    Action::Hide | Action::CancelDecoder(_) => r.height() > 50,
                    Action::Drop(_) => true,
                    _ => false,
                };
                (!excluded).then_some(i)
            })
    }

    fn stops(&self) -> Vec<usize> {
        let mut stops = Vec::new();
        let mut row = false;
        for index in self.focusable() {
            let a = self.buttons[index].1;
            if !self.primary(a) || matches!(a, Action::RunCommand(_)) {
                continue;
            }
            let track = matches!(a, Action::Track(_));
            if track && std::mem::replace(&mut row, true) {
                continue;
            }
            stops.push(index);
        }
        stops
    }

    pub(super) fn set_cursor(&mut self, index: Option<usize>) {
        if self.menu.is_none() {
            self.keyboard.main = index
        } else {
            self.keyboard.overlay = index
        }
    }

    pub(super) fn active_index(&self) -> Option<usize> {
        if self.menu != self.input_owner {
            return None;
        }
        let same = self.menu == self.keyboard.owner;
        match self.menu {
            None => self.keyboard.main,
            Some(_) if same => self.keyboard.overlay,
            Some(_) => None,
        }
    }

    pub(super) fn focused_control(&self) -> Option<(Rect, Action)> {
        self.buttons.get(self.active_index()?).copied()
    }

    // A shortcut may change the selection before the next frame. Keep the
    // group's single Tab stop in sync without taking focus from other controls.
    pub(super) fn follow_layout(&mut self) {
        if self.menu.is_some() || !matches!(self.focused_control(), Some((_, A::View(_)))) {
            return;
        }
        self.keyboard.main = self
            .buttons
            .iter()
            .position(|(_, a)| matches!(a, A::View(layout) if *layout == self.layout));
    }

    pub(super) fn refresh_focus(&mut self) {
        if self.keyboard.owner == self.menu {
            return;
        }
        // When a menu closes, the toolbar is available again.
        self.follow_layout();
        self.keyboard.owner = self.menu;
        self.keyboard.consent = None;
        let start = match self.menu {
            Some(Menu::Decoder(id)) => self.focusable().find(|i| {
                let a = self.buttons[*i].1;
                matches!(a,Action::CancelDecoder(n) if n==id)
            }),
            Some(Menu::Unsaved) => self
                .focusable()
                .find(|i| matches!(self.buttons[*i].1, Action::Hide)),
            Some(menu) if events::typing(Some(menu)) => self
                .focusable()
                .find(|i| matches!(self.buttons[*i].1, Action::Field)),
            _ => None,
        };
        self.keyboard.overlay = start;
    }

    pub(super) fn pointer_focus(&mut self, x: i32, y: i32) {
        let chosen = self
            .buttons
            .iter()
            .rposition(|(r, _)| r.contains_point((x, y)));
        let action = chosen.map(|i| self.buttons[i].1);
        if events::typing(self.menu) && !matches!(action, Some(Action::Field)) {
            return;
        }
        let retain = action.is_some_and(adjustable) || self.menu == Some(Menu::Commands);
        self.set_cursor(if retain { chosen } else { None });
        self.focus = None;
    }

    fn choose_index(&self, indices: &[usize], back: bool) -> Option<usize> {
        let n = indices.len();
        if n == 0 {
            return None;
        }
        let current = self.active_index();
        let i = indices.iter().position(|v| Some(*v) == current);
        let next = if back {
            (i.unwrap_or(0) + n - 1) % n
        } else {
            i.map_or(0, |i| (i + 1) % n)
        };
        Some(indices[next])
    }

    fn change_group(&mut self, action: Action, back: bool) -> Option<Action> {
        let all = self
            .focusable()
            .filter(|i| same_group(action, self.buttons[*i].1))
            .collect::<Vec<_>>();
        let index = self.choose_index(&all, back)?;
        self.set_cursor(Some(index));
        Some(self.buttons[index].1)
    }
}

impl Player {
    fn traverse(&mut self, back: bool) -> Action {
        let indices = self.ui.stops();
        let next = self.ui.choose_index(&indices, back);
        self.ui.set_cursor(next);
        self.ui.rows.active = false;
        self.ui.beside.nav.pointer();
        self.ui.focus = match self.ui.focused_control().map(|(_, a)| a) {
            Some(Action::Slide(d)) => Some(d),
            Some(Action::Interval) => Some(Dial::Interval),
            Some(Action::Line) => Some(Dial::Band(self.band())),
            _ => None,
        };
        Action::Keep
    }

    fn shared_focus_unavailable(&self) -> bool {
        let menu = self.ui.menu;
        matches!(menu, Some(Menu::Style | Menu::Preferences(_)))
            || self.ui.input_owner != menu
            || self.ui.beside.open.is_some()
    }

    pub(super) fn focus_key(&mut self, k: K, back: bool) -> Option<Action> {
        if self.shared_focus_unavailable() {
            return None;
        }

        if k == K::Tab {
            return Some(self.traverse(back));
        }
        let (_, a) = self.ui.focused_control()?;
        if matches!(a, Action::Field) {
            return None;
        }
        if matches!(k, K::Return | K::KpEnter | K::Space) {
            return Some(activate(a, k, self.ui.menu));
        }
        if !matches!(k, K::Right | K::Down | K::Up | K::Left) {
            return None;
        }
        self.arrow(a, matches!(k, K::Left | K::Up))
    }

    fn arrow(&mut self, a: Action, reverse: bool) -> Option<Action> {
        let menu = self.ui.menu;
        match a {
            A::Volume => Some(A::Key(if reverse { K::Down } else { K::Up })),
            Action::Seek => Some(Action::Skip(if reverse { -5 } else { 5 })),
            Action::Track(_) => None,
            Action::Line | Action::Interval | Action::Slide(_) => None,
            _ if same_group(a, a) => self.ui.change_group(a, reverse),
            _ if matches!(menu, Some(Menu::Defaults | Menu::Decoder(_))) => {
                Some(self.traverse(reverse))
            }
            _ => None,
        }
    }
}

fn activate(a: Action, k: K, menu: Option<Menu>) -> Action {
    // A click on the transport leaves its slider focused for arrow keys.
    if adjustable(a) && menu.is_none() && k == K::Space {
        return Action::Key(K::Space);
    }
    let discard = matches!(a, A::Resolve(library::Decision::Discard));
    if adjustable(a) || discard && k != K::Space {
        Action::Keep
    } else {
        a
    }
}

#[test]
fn space_after_seeking_controls_playback_only_outside_a_dialog() {
    for a in [A::Volume, A::Seek, A::Interval] {
        assert!(matches!(activate(a, K::Space, None), A::Key(K::Space)));
        assert!(matches!(activate(a, K::Return, None), A::Keep));
        let modal = Some(Menu::Unsaved);
        assert!(matches!(activate(a, K::Space, modal), A::Keep));
    }
}

#[test]
fn decoder_starts_on_cancel_and_moves_both_ways() {
    let area = Rect::new(0, 0, 160, 24);
    let mut ui = Desktop::default();
    ui.menu = Some(Menu::Decoder(4));
    ui.input_owner = ui.menu;
    ui.buttons = vec![
        (area, Action::CancelDecoder(4)),
        (area, Action::Consent(4, true)),
    ];
    ui.refresh_focus();
    assert_eq!(ui.active_index(), Some(0));
    for back in [false, true] {
        assert_eq!(ui.choose_index(&ui.stops(), back), Some(1));
    }
    ui.buttons.pop();
    assert_eq!(ui.choose_index(&ui.stops(), false), Some(0));
}

#[cfg(test)]
fn layout_toolbar() -> Desktop {
    let area = Rect::new(0, 0, 90, 23);
    Desktop {
        buttons: vec![
            (area, A::Menu(Menu::View)),
            (area, A::View(Layout::Split)),
            (area, A::View(Layout::Cinema)),
            (area, A::View(Layout::Compact)),
            (area, A::Details),
        ],
        ..Desktop::default()
    }
}

#[test]
fn layout_shortcut_keeps_the_selected_tab_stop_and_arrow_origin() {
    let mut ui = layout_toolbar();
    ui.set_cursor(Some(1));
    ui.layout = Layout::Cinema;
    ui.follow_layout();
    assert_eq!(ui.active_index(), Some(2));
    assert_eq!(ui.stops(), [0, 2, 4]);
    assert_eq!(ui.choose_index(&ui.stops(), false), Some(4));
    assert_eq!(ui.choose_index(&ui.stops(), true), Some(0));
    let next = ui.change_group(A::View(ui.layout), false);
    assert!(matches!(next, Some(A::View(Layout::Compact))));
}

#[test]
fn layout_shortcut_preserves_unrelated_focus_and_resumes_after_menus() {
    let mut ui = layout_toolbar();
    for cursor in [None, Some(0)] {
        ui.set_cursor(cursor);
        ui.follow_layout();
        assert_eq!(ui.active_index(), cursor);
    }
    ui.set_cursor(Some(1));
    ui.menu = Some(Menu::View);
    ui.input_owner = ui.menu;
    ui.refresh_focus();
    ui.layout = Layout::Compact;
    ui.menu = None;
    ui.follow_layout();
    assert_eq!(ui.active_index(), None);
    ui.input_owner = None;
    ui.refresh_focus();
    assert_eq!(ui.active_index(), Some(3));
}
