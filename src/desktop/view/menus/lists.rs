//! Build queue, playback and recovery menus.
use super::*;

pub(super) fn rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    match menu {
        M::Main => {
            for (menu, name) in TITLES {
                let title = p.menu_title(menu, name);
                items.push((format!("{title}    ›"), Menu(menu), false));
            }
        }
        M::Tabs => tabs(p, items),
        M::Library => library(&p.ui, items),
        M::Marks | M::Saved => saved(menu, &p.ui, items),
        M::Recent => recent(&p.ui, items),
        M::Continue => history(&p.ui, items, true),
        M::Play => play_rows(p, items),
        M::Name | M::Search | M::AddTo | M::Bookmark => {
            input(menu, &p.ui, items);
        }
        _ => unreachable!("expected a queue menu"),
    }
}

fn tabs(p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let shown = ui.lib.place();
    let tabs = ui.lib.tabs(p.list.len());
    for (i, (name, n)) in tabs.into_iter().enumerate() {
        let row = format!("{name}    {}", queue::files(n));
        items.push((row, Tab(Some(i)), i == shown))
    }
    items.push((String::new(), Keep, false));
    items.push(("New queue    Ctrl+T".into(), Tab(None), false));
}

fn library(ui: &Desktop, items: &mut Vec<Row>) {
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    item("Sort and filter    ›", Beside(Side::Sort));
    item("Save as playlist…    Ctrl+S", Dialog(D::Save));
    item("Saved playlists    ›", Beside(Side::Saved));
    item("Bookmarks    ›", Beside(Side::Marks));
    items.push((
        "Watch this folder for new files".into(),
        Watch,
        ui.watch.root.is_some(),
    ));
    items.push((String::new(), Keep, false));
    items.push(("Remove the playing file    Delete".into(), Remove, false));
    items.push(("Remove all files".into(), Clear, false));
}

fn saved(menu: M, ui: &Desktop, items: &mut Vec<Row>) {
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    match menu {
        M::Saved => {
            if ui.lib.saved.is_empty() {
                item("No saved playlists", Hide)
            }
            for (i, p) in ui.lib.saved.iter().enumerate() {
                item(&filename(p), Saved(i))
            }
        }
        M::Marks => {
            if ui.lib.marks.is_empty() {
                item("No bookmarks", Hide)
            }
            for (i, (name, _, t)) in ui.lib.marks.iter().enumerate() {
                item(&format!("{}  {}", clock(*t), name), Mark(i))
            }
        }
        _ => unreachable!("expected saved files"),
    }
}

fn input(menu: M, ui: &Desktop, items: &mut Vec<Row>) {
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    match menu {
        M::AddTo => {
            item("Files…    Ctrl+A", Dialog(D::Add));
            item("Folder…", Dialog(D::AddFolder));
            item("Network address…", AddAddress);
        }
        M::Search => {
            item(&format!("Filter   {}_", ui.lib.query), Hide);
            item("Enter to apply · Escape to clear", Hide);
        }
        M::Name | M::Bookmark => {
            item(
                &format!("Name    {}_", ui.lib.input),
                Store(menu == M::Bookmark),
            );
            item("Save    Enter", Store(menu == M::Bookmark));
        }

        _ => unreachable!("expected an input menu"),
    }
}

fn recent(ui: &Desktop, items: &mut Vec<Row>) {
    if ui.history.file.is_some() {
        let on = ui.session.enabled();
        items.push(("Recover interrupted sessions".into(), Recovery, on));
        if ui.session.available() {
            let restore = "Restore interrupted queue";
            let discard = "Discard interrupted queue";
            items.push((restore.into(), RestoreQueue, false));
            items.push((discard.into(), DiscardQueue, false));
        }
    }
    let keep = ui.history.keep;
    let label = "Remember recently played files";
    items.push((label.into(), Remember(!keep), keep));
    if keep {
        history(ui, items, false);
        items.push(("Continue watching…".into(), Menu(M::Continue), false));
        items.push(("Clear the list".into(), Forget, false))
    } else {
        let off = "No list is kept while this is off";
        items.push((off.into(), Hide, false));
        if ui.history.leftover {
            let remove = "Delete the list of an earlier version";
            items.push((remove.into(), Forget, false));
        }
    }
}

fn history(ui: &Desktop, items: &mut Vec<Row>, unfinished: bool) {
    let before = items.len();
    for (i, (path, time)) in ui.history.recent.iter().enumerate() {
        if !unfinished || *time > 0. {
            let label = format!("{}    {}", filename(path), clock(*time));
            items.push((label, Recent(i), false));
        }
    }
    if unfinished && items.len() == before {
        items.push(("No unfinished tracks".into(), Hide, false));
    }
}

fn play_rows(p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    let play = if p.playing { "Pause" } else { "Play" };
    item(&format!("{play}    Space"), Key(K::Space));
    item("Stop    S", Key(K::S));
    item("Next    N", Key(K::N));
    item("Previous    P", Key(K::P));
    item("Chapters…    J", Menu(M::Chapters));
    item("Next picture    .", Key(K::Period));
    item("Previous picture    ,", Key(K::Comma));
    item("Faster    =", Key(K::Equals));
    item("Slower    -", Key(K::Minus));
    if !p.media.as_ref().is_some_and(|m| m.live) {
        item("Loop from here    [", Key(K::LeftBracket));
        item("Loop until here    ]", Key(K::RightBracket));
    }
    item("Clear loop    \\", Key(K::Backslash));
    repeat(p, items);
    if ui.segment.busy() {
        items.push(("Cancel segment export".into(), Segment, false));
    } else if matches!(p.marks, [Some(_), Some(_)]) {
        items.push(("Export A–B segment".into(), Segment, false));
    }
    items.extend(ui.analysis.rows());
}

fn repeat(p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    items.push(("Shuffle    X".into(), Key(K::X), ui.shuffle));
    let repeat = if p.repeat {
        "one"
    } else if ui.repeat_all {
        "all"
    } else {
        "off"
    };
    items.push((
        format!("Repeat    {repeat}    R"),
        Key(K::R),
        p.repeat || ui.repeat_all,
    ));
    items.push(("Skip missing parts".into(), SkipMissing, ui.history.skip));
}
