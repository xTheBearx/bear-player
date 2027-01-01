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
        M::Recent => recent(&p.ui, items, true),
        M::Continue => history(&p.ui, items, true),
        M::Play => play_rows(p, items),
        M::Name | M::Search | M::AddTo | M::Bookmark => {
            input(menu, items);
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
    tab_commands(ui, items);
}

pub(super) fn tab_commands(ui: &Desktop, items: &mut Vec<Row>) {
    items.push(("New queue    Ctrl+T".into(), Tab(None), false));
    items.push(("Previous queue".into(), Navigate(false), false));
    items.push(("Next queue".into(), Navigate(true), false));
    items.push(("Close queue".into(), CloseCurrent, false));
    if ui.lib.can_reopen() {
        items.push(("Reopen queue    Ctrl+Shift+T".into(), ReopenTab, false));
    }
}

fn library(ui: &Desktop, items: &mut Vec<Row>) {
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    if ui.lib.can_undo(false) {
        item("Undo    Ctrl+Z", Revision(false));
    }
    if ui.lib.can_undo(true) {
        item("Redo    Ctrl+Y", Revision(true));
    }
    item("Select all", SelectAll);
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

fn input(menu: M, items: &mut Vec<Row>) {
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    match menu {
        M::AddTo => {
            item("Files…    Ctrl+Shift+O", Dialog(D::Add));
            item("Folder…", Dialog(D::AddFolder));
            item("Network address…", AddAddress);
        }
        M::Search => {
            item("Filter", Field);
            item("Esc clears the filter, then closes it", Keep);
        }
        M::Name | M::Bookmark => {
            item("Name", Field);
            item("Save    Enter", Store(menu == M::Bookmark));
        }

        _ => unreachable!("expected an input menu"),
    }
}

pub(super) fn recent(ui: &Desktop, items: &mut Vec<Row>, files: bool) {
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
        if files {
            history(ui, items, false);
        }
        let more = Beside(Side::List(M::Continue));
        items.push(("Continue watching    ›".into(), more, false));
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
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    let play = if p.playing { "Pause" } else { "Play" };
    item(&format!("{play}    Space"), Key(K::Space));
    item("Stop    S", Key(K::S));
    item("Next    N", Key(K::N));
    item("Previous    P", Key(K::P));
    item("Back five seconds", Skip(-5));
    item("Forward five seconds", Skip(5));
    item("Previous chapter", Key(K::PageUp));
    item("Next chapter", Key(K::PageDown));
    item("Chapters    J   ›", Beside(Side::List(M::Chapters)));
    item("Next picture    .", Key(K::Period));
    item("Previous picture    ,", Key(K::Comma));
    if !p.media.as_ref().is_some_and(|m| m.source.live) {
        item("Loop from here    [", Key(K::LeftBracket));
        item("Loop until here    ]", Key(K::RightBracket));
    }
    item("Clear loop    \\", Key(K::Backslash));
    if !p.is_still() {
        items.push(choices::row(p, Kind::Speed));
    }
    repeat(p, items);
    segment_row(p, items);
    items.extend(p.ui.analysis.rows());
}
fn segment_row(p: &Player, items: &mut Vec<Row>) {
    if p.ui.segment.busy() {
        items.push(("Cancel segment export".into(), Segment, false));
    } else if matches!(p.marks, [Some(_), Some(_)]) {
        items.push(("Export A–B segment".into(), Segment, false));
    }
}

fn repeat(p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    items.push(("Shuffle    X".into(), Key(K::X), ui.shuffle));
    items.push(choices::row(p, Kind::Repeat));
    items.push(("Skip missing parts".into(), SkipMissing, ui.history.skip));
}

pub(super) fn question(lib: &library::Library) -> Vec<Row> {
    use library::Decision;
    let mut items = Vec::new();
    if let Some((question, count)) = lib.question() {
        items.push((question.into(), Keep, false));
        if lib.saving {
            items.push(("Waiting for the playlist save…".into(), Keep, false));
        } else if count > 0 {
            items.push((
                format!("Save all ({count})"),
                Resolve(Decision::Save),
                false,
            ));
            items.push(("Discard changes".into(), Resolve(Decision::Discard), false));
        } else {
            let remove = Resolve(Decision::Discard);
            items.push(("Delete permanently".into(), remove, false));
        }
    }
    items.push(("Cancel    Esc".into(), Hide, false));
    items
}

pub(super) fn context(p: &Player, row: Option<usize>) -> Vec<Row> {
    let mut items = vec![];
    let mut keep = |name: &str, action| items.push((name.to_owned(), action, false));
    if let Some(i) = row {
        keep("Play", Track(i));
        keep("Remove this file", Drop(i));
        if p.ui.rows.count() > 1 {
            keep("Remove selected files", Remove);
        }
        keep("Select all", SelectAll);
        keep("Filter…", Menu(M::Search));
        keep("Queue commands", Menu(M::Library));
    } else {
        keep(if p.playing { "Pause" } else { "Play" }, Key(K::Space));
        keep("Full screen", Key(K::F));
        keep("Audio", Menu(M::Audio));
        keep("Captions", Menu(M::Subtitles));
        keep("File details", Details);
    }
    items
}
