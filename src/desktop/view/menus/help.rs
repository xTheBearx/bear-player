//! In-app help, playback diagnostics and manual update controls.

use super::{Action, Desktop, K, M, Player, Row, VERSION};
use Action::*;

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
        M::Help => {
            items.push((format!("{GUIDE}    F1"), Menu(M::Guide), false));
            items.push(statistics(p));
            items.push(("Check for updates…".into(), CheckUpdate, false));
            items.push(("About Bear Player".into(), Menu(M::About), false));
            items.push(("Diagnostics…".into(), Menu(M::Diagnostics), false));
        }
        M::Diagnostics => {
            items.extend(p.report().into_iter().map(|s| (s, Keep, false)));
            items.push(("Copy report".into(), Report, false));
        }
        M::Guide => guide(items),
        M::About => {
            items.push(("Bear Player".into(), Keep, false));
            items.push((VERSION.into(), Keep, false));
            items.push(("GNU GPL version 3 or later".into(), Keep, false));
        }
        M::Updates => return update_rows(&p.ui, items),
        _ => unreachable!("not a Help menu"),
    }
    if menu != M::Help {
        items.push(("‹ Help".into(), Menu(M::Help), false));
        items.push(("Close    Esc".into(), Hide, false));
    }
}

fn guide(items: &mut Vec<Row>) {
    for line in [
        GUIDE,
        "Drop files here or press Ctrl+O to open.",
        "Press Space to pause or resume.",
        "Click or drag the timeline to jump.",
        "Use ← or → to skip five seconds.",
        "Use ↑ or ↓ to change the volume.",
        "Press F to enter or leave full screen.",
        "Press Q to show or hide the queue.",
        "Press Ctrl+I to see file details.",
        "Open › with Right. Choose a value with Enter.",
        "Preview captions under Captions › Appearance.",
        "Press Ctrl+E to preview sound effects.",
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
    if ui.updates.tag().is_some() {
        item("Download and verify", DownloadUpdate);
    } else if ui.updates.ready() {
        item("Install and quit", InstallUpdate);
    } else if !ui.updates.busy() {
        item("Check again", CheckUpdate);
    }
    item("Cancel    Esc", Hide);
}
