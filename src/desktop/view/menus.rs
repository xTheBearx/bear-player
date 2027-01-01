//! Build each popup's rows without depending on menu placement or scrolling.
use super::*;
use crate::desktop::Menu as M;
use Action::*;
use M::{About, Guide, Help, Updates};
use choices::Kind;
use dials::{Dial, Side};
use files::Dialog as D;

mod decoder;
mod help;
mod lists;
mod repair;
mod search;
mod tracks;
pub(super) use super::labels::Row;

pub(super) fn rows(menu: M, p: &Player, b: &Bar, show: bool) -> Vec<Row> {
    let mut items = vec![];
    match menu {
        M::Context(row) => items = lists::context(p, row),
        M::Unsaved => items = lists::question(&p.ui.lib),
        M::Photograph => items = p.photo_info_rows(),
        M::View => view_rows(b.c.window().is_always_on_top(), p, show, &mut items),
        M::Video => items = video_rows(p),
        M::Repeat => items = choices::rows(p, Kind::Repeat),
        M::Decoder(id) => items = decoder::prompt(id, p.can_trust_file()),
        M::Size | M::Color => appearance_rows(menu, p, &mut items),
        M::Style | M::Sound | M::Defaults | M::Preferences(_) | M::Commands => return items,
        _ => track_or_source_rows(menu, p, &mut items, b.f),
    }
    p.label_bindings(&mut items);
    items
}

fn track_or_source_rows(menu: M, p: &Player, items: &mut Vec<Row>, f: &Font) {
    match menu {
        M::Devices | M::Audio => tracks::audio_rows(menu, p, items),
        M::Secondary | M::Subtitles | M::Find | M::Align => tracks::caption_rows(menu, p, items),
        M::Chapters | M::Disc => tracks::disc_rows(menu, p, items),
        _ => source_rows(menu, p, items, f),
    }
}

fn source_rows(menu: M, p: &Player, items: &mut Vec<Row>, font: &Font) {
    match menu {
        M::Main
        | M::Tabs
        | M::AddTo
        | M::Library
        | M::Saved
        | M::Marks
        | M::Search
        | M::Name
        | M::Bookmark
        | M::Recent
        | M::Continue
        | M::Play => {
            lists::rows(menu, p, items);
        }
        M::Playlist | M::Network | M::Servers => network_rows(menu, p, items),
        M::Hevc(mode) => repair::rows(items, mode, &p.ui.mend, font),
        M::Files => file(items),
        Help | Guide | About | Updates | M::Diagnostics => {
            help::rows(menu, p, items);
        }
        _ => unreachable!("expected source or help menu"),
    }
}

fn playlist_rows(ui: &Desktop, items: &mut Vec<Row>) {
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    if let Some(request) = &ui.pending_playlist {
        item("Allow network entries in this playlist?", Keep);
        item(&request.description(), Keep);
        item("Connections can reveal your IP address.", Keep);
        if request.has_local() {
            item(
                "Open local files only    Enter",
                Playlist(playlist::Choice::Local),
            );
        }
        item("Cancel    Esc", Hide);
        item(
            "Allow network entries this time",
            Playlist(playlist::Choice::Allow),
        );
    }
}

fn server_rows(ui: &Desktop, items: &mut Vec<Row>) {
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    item("Refresh media servers", Browse(None));
    if ui.servers.back() {
        item("‹ Back", Back)
    }
    if !ui.servers.status().is_empty() {
        item(ui.servers.status(), Hide)
    }
    for (i, title) in ui.servers.titles().enumerate() {
        item(title, Browse(Some(i)))
    }
}

fn network_rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    match menu {
        M::Playlist => playlist_rows(ui, items),
        M::Network => {
            item("Address", Field);
            item(
                if ui.append {
                    "Add to the queue     Enter"
                } else {
                    "Open media     Enter"
                },
                Connect(false),
            );
            item("Live radio     Ctrl+Enter", Connect(true));
            items.push(choices::row(p, Kind::Buffer));
            items.push(("Cancel    Esc".into(), Hide, false));
        }
        M::Servers => server_rows(ui, items),

        _ => unreachable!("not a network menu"),
    }
}

fn file(items: &mut Vec<Row>) {
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    item("Open files…    Ctrl+O", Dialog(D::Open));
    item("Open folder…    Ctrl+D", Dialog(D::Folder));
    item("Add files to the queue…    Ctrl+Shift+O", Dialog(D::Add));
    item("Paste network address…", PasteAddress);
    item("Open from    ›", Beside(Side::From));
    item("", Keep);
    item("This file    ›", Beside(Side::This));
    item("Queue and playlists    ›", Beside(Side::Lists));
    item("Repair activity…", repair::activity(0));
    item("Default apps…", Menu(M::Defaults));
    item("Quit", Quit);
    let scan = crate::antivirus::enabled();
    items.push(("Scan before playback".into(), Scan, scan));
}

fn layout_rows(ui: &Desktop, show: bool, items: &mut Vec<Row>) {
    let full = ui.full;
    // The views differ in the window only.
    let views = [
        ("Split    1", Layout::Split),
        ("Cinema    2", Layout::Cinema),
        ("Compact    3", Layout::Compact),
    ];
    for (name, v) in views.into_iter().filter(|_| !full) {
        items.push((name.into(), View(v), ui.layout == v))
    }
    let (queue, facts) = if full {
        (ui.over == Some(false), ui.over == Some(true))
    } else {
        (show && !ui.facts, ui.facts)
    };
    items.push(("Queue    Q".into(), ToggleQueue, queue));
    items.push(("File details    Ctrl+I".into(), Details, facts));
}

fn view_rows(top: bool, p: &Player, show: bool, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let full = ui.full;
    layout_rows(ui, show, items);
    view_styles(ui, items);
    items.push(("Full screen    F".into(), Key(K::F), full));
    items.push((
        "Picture in picture    Y".into(),
        Key(K::Y),
        ui.pip.is_some(),
    ));
    items.push(("Always on top    U".into(), Key(K::U), top));
    items.push(help::statistics(p));
    items.push(("Diagnostics…".into(), Menu(M::Diagnostics), false));
    items.push((
        "Search commands…    Ctrl+K".into(),
        Menu(M::Commands),
        false,
    ));
    let prefs = Menu(M::Preferences(preferences::Page::Main));
    items.push(("Preferences…    Ctrl+,".into(), prefs, false));
}

fn view_styles(ui: &Desktop, items: &mut Vec<Row>) {
    for v in Look::ALL {
        items.push((v.name().into(), SelectLook(v), v == ui.history.look))
    }
    items.push((
        "Accent color    ›".into(),
        Beside(Side::List(M::Color)),
        false,
    ));
    items.push((
        "Interface size    ›".into(),
        Beside(Side::List(M::Size)),
        false,
    ));
}

fn video_rows(p: &Player) -> Vec<Row> {
    let photo = p.is_photo();
    let mut items = if photo {
        p.image_rows()
    } else {
        let mut tools = Vec::new();
        video_tools(p, &mut tools);
        tools
    };
    let graphics = !photo && p.ui.card != bear_player::Card::Nothing;
    decoder::append(&mut items, graphics, p.ui.history.card, p.decoder_on());
    items
}

fn video_tools(p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    if p.list
        .get(p.idx)
        .is_some_and(|p| p.extension().is_some_and(|e| e == "dvd"))
    {
        item("DVD menu…", Menu(M::Disc))
    }
    item("Tools", Keep);
    item(
        if ui.compare.active() {
            "Close comparison    F7"
        } else {
            "Compare video…    F7"
        },
        Key(K::F7),
    );
    item("Save frame PNG    F8", Key(K::F8));
    item("Save contact sheet    F9", Key(K::F9));
    items.push(choices::row(p, Kind::Inspector));
    items.push(choices::row(p, Kind::Slideshow));
    items.push(("Picture".into(), Keep, false));
    picture_rows(p, items);
}

fn picture_rows(p: &Player, items: &mut Vec<Row>) {
    items.extend(p.ui.picture.menu());
    items.push(choices::row(p, Kind::Deinterlace));
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    item("Zoom", Slide(Dial::Zoom));
    for (i, name) in ["Brightness", "Contrast", "Saturation", "Gamma"]
        .into_iter()
        .enumerate()
    {
        item(name, Slide(Dial::Tone(i)))
    }
    item("Reset picture", Adjust(picture::Adjustment::Reset));
}

fn appearance_rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    match menu {
        M::Size => {
            let own = ui.history.size;
            items.push(("As the desktop".into(), Size(None), own.is_none()));
            for v in zoom::SIZES {
                items.push((format!("{v} %"), Size(Some(v)), own == Some(v)))
            }
        }
        M::Color => {
            items.push(("Blue".into(), Accent(None), ui.history.accent.is_none()));
            for (i, s) in ["Amber", "Mint", "Sky", "Violet", "Rose", "Lime"]
                .iter()
                .enumerate()
            {
                items.push((s.to_string(), Accent(Some(i)), Some(i) == ui.history.accent))
            }
        }

        _ => unreachable!("not a appearance menu"),
    }
}

pub(super) fn side_rows(side: Side, p: &Player, b: &Bar) -> Vec<Row> {
    let mut items = match side {
        Side::Pages => p.page_rows(),
        Side::List(menu) => rows(menu, p, b, false),
        _ => command_group(side, p),
    };
    p.label_bindings(&mut items);
    items
}

fn command_group(side: Side, p: &Player) -> Vec<Row> {
    let ui = &p.ui;
    let row = |s: &str, a| (s.to_string(), a, false);
    match side {
        Side::Pages | Side::List(_) => Vec::new(),
        Side::Choice(kind) => choices::rows(p, kind),
        Side::From => vec![
            row("Network address…    Ctrl+N", Menu(M::Network)),
            row("Local media servers…", Browse(None)),
        ],
        Side::This => repair::this_file(ui.generation),
        Side::Lists => repair::queue(),
        Side::Sort => sort_rows(ui),
        Side::Saved => vec![
            row("Open a saved playlist…", Menu(M::Saved)),
            row("Save the files shown here…", Name(false)),
            row("Save a smart folder rule…", Name(true)),
        ],
        Side::Marks => vec![
            row("Bookmark this position…    Ctrl+B", Menu(M::Bookmark)),
            row("Bookmarks…", Menu(M::Marks)),
        ],
    }
}

fn sort_rows(ui: &Desktop) -> Vec<Row> {
    let row = |s: &str, a| (s.to_string(), a, false);

    let mut all = vec![
        row("Sort by name", Sort(0)),
        row("Sort in episode order", Sort(1)),
        row("Group by file type", Sort(2)),
        row("Reverse the order", Sort(3)),
        row("Show", Keep),
    ];
    let kinds = library::FILTERS.iter().enumerate();
    let active = ui.lib.filter;
    all.extend(kinds.map(|(i, s)| (s.to_string(), Filter(i), active == i)));
    all
}
