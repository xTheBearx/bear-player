//! Lay out enabled transport buttons without leaving inactive hit targets.

use super::*;
type Track = (i32, i32, i32);

pub(super) fn transport(b: &mut Bar, p: &Player, w: i32, bottom: i32) -> Track {
    let theme = b.theme;
    fill(b.c, rect(0, bottom, w, 112), theme.chrome);
    look::line(b.c, (0, bottom), (w, bottom), theme.edge);
    let status = bottom + 112 - look::tokens::STATUS;
    look::line(b.c, (0, status), (w, status), theme.edge);
    let y = bottom + if p.is_still() { 59 } else { 54 };
    let x = transport_buttons(b, p, y);
    full_screen(b, p, w, y);
    if p.is_still() {
        b.still_controls(x, bottom, w, p)
    } else {
        let track = (20, w - 40, bottom);
        b.position(track, p);
        let x = if p.ui.preferences.shows(K::C) {
            b.captions(rect(x, y - 16, 32, 32), p);
            x + 44
        } else {
            x + 8
        };
        let (now, end) = time(p);
        let text = format!("{now} / {end}");
        let at = (x, y + 5);
        label(b.c, b.f, &text, at, 14., theme.ink, w - 200 - x);
        b.volume(w - 190, y, 92, p);
        track
    }
}

fn full_screen(b: &mut Bar, p: &Player, w: i32, y: i32) {
    let full = rect(w - 46, y - 16, 32, 32);
    if p.ui.preferences.shows(K::F) {
        b.flat(full, Icon::Full, Action::Key(K::F), false);
    }
}

fn transport_action(key: K) -> Action {
    match key {
        K::R => Action::Menu(Menu::Repeat),
        _ => Action::Key(key),
    }
}

fn transport_controls(p: &Player) -> [(Icon, K, bool); 6] {
    let ui = &p.ui;
    let play = if p.playing { Icon::Pause } else { Icon::Play };
    [
        (Icon::Previous, K::P, false),
        (play, K::Space, false),
        (Icon::Next, K::N, false),
        (Icon::Stop, K::S, false),
        (Icon::Shuffle, K::X, ui.shuffle),
        (Icon::Repeat, K::R, p.repeat || ui.repeat_all),
    ]
}

fn transport_buttons(b: &mut Bar, p: &Player, y: i32) -> i32 {
    let (theme, ui) = (b.theme, &p.ui);
    let mut x = 14;
    for (icon, key, active) in transport_controls(p) {
        if !ui.preferences.shows(key) {
            continue;
        }
        let size = if key == K::Space { 40 } else { 32 };
        if key == K::X {
            look::line(b.c, (x + 5, y - 12), (x + 5, y + 12), theme.edge);
            x += 12
        }
        let r = rect(x, y - size / 2, size, size);
        b.flat(r, icon, transport_action(key), active);
        if key == K::R && p.repeat {
            label(
                b.c,
                crate::ui_type::bold(b.f),
                "1",
                (x + 25, y + 12),
                10.,
                theme.on_chip,
                8,
            )
        }
        x += size + 2
    }
    x
}

pub(super) fn views(b: &mut Bar, ui: &Desktop, w: i32, show: bool) {
    let f = b.f;
    let views = [
        (Some(Icon::Split), "Split", Action::View(Layout::Split)),
        (Some(Icon::Cinema), "Cinema", Action::View(Layout::Cinema)),
        (
            Some(Icon::Compact),
            "Compact",
            Action::View(Layout::Compact),
        ),
    ];
    b.switch((6, 29, 25), &views, None, &ui.pills[0]);
    let n = measure(f, "Details", TEXT) + 40;
    b.tab(
        (w - n, 28),
        (Icon::Details, "Details"),
        Action::Details,
        ui.facts,
    );
    let n = n + measure(f, "Queue", TEXT) + 40;
    let queue = show && !ui.facts;
    b.tab(
        (w - n, 28),
        (Icon::Queue, "Queue"),
        Action::ToggleQueue,
        queue,
    );
}
