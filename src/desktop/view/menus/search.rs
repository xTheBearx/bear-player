//! Index menu commands without walking media, devices, saved paths or cues.
use super::*;
use palette::Entry;

impl Player {
    pub(in crate::desktop) fn command_items(&self) -> Vec<Entry> {
        let mut items = vec![];
        let menus = TITLES.map(|(menu, _)| menu);
        let queue = [M::Library, M::Tabs, M::AddTo];
        for menu in menus.into_iter().chain(queue) {
            let mut rows = commands(menu, self);
            self.label_bindings(&mut rows);
            for (index, row) in rows.into_iter().enumerate() {
                append(&mut items, self, (menu, index), row);
            }
        }
        if self.list.get(self.idx).is_some() {
            let mut context = lists::context(self, Some(self.idx));
            self.label_bindings(&mut context);
            for row in context {
                if matches!(row.1, Menu(M::Search)) {
                    append(&mut items, self, (M::Context(Some(self.idx)), 0), row);
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        items.retain(|entry| seen.insert(entry.name.clone()));
        items
    }
}

fn commands(menu: M, p: &Player) -> Vec<Row> {
    let mut rows = vec![];
    match menu {
        M::Files => file(&mut rows),
        // Search has no check marks. Window flags here affect only those.
        M::View => view_rows(false, p, false, &mut rows),
        M::Audio => tracks::audio_commands(p, &mut rows),
        M::Video => rows = video_rows(p),
        M::Subtitles => tracks::caption_commands(p, &mut rows),
        M::Recent => lists::recent(&p.ui, &mut rows, false),
        M::Help => help::rows(menu, p, &mut rows),
        M::Tabs => lists::tab_commands(&p.ui, &mut rows),
        M::Library | M::AddTo | M::Play => lists::rows(menu, p, &mut rows),
        _ => (),
    }
    rows
}

fn children(side: Side, p: &Player) -> Vec<Row> {
    let mut rows = vec![];
    match side {
        Side::List(m @ (M::Size | M::Color)) => appearance_rows(m, p, &mut rows),
        Side::List(M::Devices) => tracks::channels(p, &mut rows),
        Side::List(_) | Side::Pages => (),
        _ => rows = command_group(side, p),
    }
    p.label_bindings(&mut rows);
    rows
}

fn append(items: &mut Vec<Entry>, p: &Player, at: (M, usize), row: Row) {
    let (owner, index) = at;
    let (label, action, _) = row;
    if matches!(action, Keep | Hide | Menu(M::Commands)) {
        return;
    }
    let (name, shortcut) = split(&label, action);
    let continued = matches!(action, Beside(Side::List(M::Continue)));
    let position = index + usize::from(continued) * p.ui.history.recent.len();
    let title = if owner == M::AddTo {
        format!("Add to queue › {name}")
    } else {
        name.to_owned()
    };
    items.push(Entry {
        name: title,
        shortcut: shortcut.to_owned(),
        enabled: p.command_enabled(action),
        owner,
        position,
        action,
    });
    if let Beside(side) = action {
        for child in children(side, p) {
            add_child(items, p, (owner, name, side), child);
        }
    }
}

fn add_child(items: &mut Vec<Entry>, p: &Player, source: (M, &str, Side), row: Row) {
    let (owner, parent, side) = source;
    let (label, action, _) = row;
    if matches!(action, Keep | Hide) {
        return;
    }
    let (name, shortcut) = split(&label, action);
    let name = if matches!(side, Side::Choice(_) | Side::List(_)) {
        format!("{parent} › {name}")
    } else {
        name.to_owned()
    };
    items.push(Entry {
        name,
        shortcut: shortcut.to_owned(),
        enabled: p.command_enabled(action),
        owner,
        position: 0,
        action,
    });
}

fn split(label: &str, action: Action) -> (&str, &str) {
    let (name, rest) = label.split_once("    ").unwrap_or((label, ""));
    let hint = rest.trim_end_matches('›').trim();
    let key = match action {
        Beside(Side::Choice(_)) => hint.rsplit_once("   ").map_or("", |v| v.1),
        Beside(Side::Pages) => "",
        _ => hint,
    };
    (name, key.trim())
}

#[test]
fn command_hints_exclude_the_current_setting_and_submenu_arrow() {
    let repeat = Beside(Side::Choice(Kind::Repeat));
    assert_eq!(split("Repeat    All   R   ›", repeat), ("Repeat", "R"));
    assert_eq!(
        split("Page    2 of 4   ›", Beside(Side::Pages)),
        ("Page", "")
    );
    assert_eq!(
        split("Open from    ›", Beside(Side::From)),
        ("Open from", "")
    );
    assert_eq!(split("Quit    Ctrl+Q", Quit), ("Quit", "Ctrl+Q"));
}
