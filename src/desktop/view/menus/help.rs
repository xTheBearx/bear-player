//! In-app help, playback diagnostics and manual update controls.

use crate::Player;
use crate::desktop::{
    Action, Desktop, Menu as M,
    view::labels::{Row, VERSION},
};
use Action::*;
use sdl2::keyboard::Keycode as K;

const GUIDE: &str = "How to use Bear Player";

pub(super) fn statistics(p: &Player) -> Row {
    (
        "Playback statistics    F3".into(),
        Key(K::F3),
        p.diagnostics,
    )
}

pub(super) fn rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    match menu {
        M::Help => return commands(items),
        M::Diagnostics => {
            items.extend(p.report().into_iter().map(|s| (s, Keep, false)));
            items.push(("Copy report".into(), Report, false));
        }
        M::Guide => return,
        M::About => about(items),
        M::Updates => return update_rows(&p.ui, items),
        _ => unreachable!("not a Help menu"),
    }
    items.push(("‹ Help".into(), Menu(M::Help), false));
    items.push(("Close    Esc".into(), Hide, false));
}

fn commands(items: &mut Vec<Row>) {
    items.push((format!("{GUIDE}    F1"), Menu(M::Guide), false));
    items.push(("Open diagnostics folder".into(), OpenDiagnostics, false));
    items.push(("Check for updates…".into(), CheckUpdate, false));
    items.push(("About Bear Player".into(), Menu(M::About), false));
}

fn about(items: &mut Vec<Row>) {
    for line in [
        "Bear Player",
        VERSION,
        "Play videos and music and view photos.",
        "GNU GPL version 3",
    ] {
        items.push((line.into(), Keep, false));
    }
}

fn update_rows(ui: &Desktop, items: &mut Vec<Row>) {
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    item(concat!("Installed   ", env!("CARGO_PKG_VERSION")), Keep);
    item(&ui.updates.message, Keep);
    if let Some(percent) = ui.updates.percent() {
        item(&format!("{percent} % · Verification follows"), Keep);
    }
    if ui.updates.installing() {
        return;
    }
    if ui.updates.manual() {
        item("Open download page", ReleasePage);
    } else if ui.updates.tag().is_some() {
        item("Download and verify", DownloadUpdate);
    } else if ui.updates.ready() {
        item("Install and quit", InstallUpdate);
    } else if !ui.updates.busy() {
        item("Check again", CheckUpdate);
    }
    item("Cancel    Esc", Hide);
}

#[test]
fn help_is_last_with_four_commands_in_order() {
    let mut rows = Vec::new();
    commands(&mut rows);
    let titles = crate::desktop::view::labels::TITLES;
    assert_eq!(titles.last(), Some(&(M::Help, "Help")));
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].0, "How to use Bear Player    F1");
    assert_eq!(rows[1].0, "Open diagnostics folder");
    assert_eq!(rows[2].0, "Check for updates…");
    assert_eq!(rows[3].0, "About Bear Player");
    assert!(matches!(rows[0].1, Menu(M::Guide)));
    assert!(matches!(rows[1].1, OpenDiagnostics));
    assert!(matches!(rows[2].1, CheckUpdate));
    assert!(matches!(rows[3].1, Menu(M::About)));
    assert!(rows.iter().all(|row| !row.2));
}

#[test]
fn about_includes_build_purpose_and_licence() {
    let mut rows = Vec::new();
    about(&mut rows);
    assert_eq!(rows[0].0, "Bear Player");
    assert!(rows[1].0.contains(env!("CARGO_PKG_VERSION")));
    assert!(rows[2].0.contains("Play videos"));
    assert!(rows[3].0.contains("GPL"));
}
