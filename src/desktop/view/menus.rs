//! Build each popup's rows without depending on menu placement or scrolling.
use super::Menu as M;
use super::*;
use Action::*;
use M::{About, Guide, Help, Updates};
use choices::Kind;
use dials::{Dial, Side};
use files::Dialog as D;

mod decoder;
mod help;
mod lists;
mod repair;
pub(super) type Row = (String, Action, bool);

pub(super) fn rows(menu: M, p: &Player, b: &Bar, show: bool) -> Vec<Row> {
    let mut items = vec![];
    match menu {
        M::Context(row) => items = lists::context(p, row),
        M::Unsaved => items = lists::question(&p.ui.lib),
        M::Photograph => items = p.photo_info_rows(),
        M::View => view_rows(b, p, show, &mut items),
        M::Devices | M::Audio => audio_rows(menu, p, &mut items),
        M::Secondary | M::Subtitles => caption_rows(menu, p, &mut items),
        M::Find | M::Align => caption_rows(menu, p, &mut items),
        M::Chapters | M::Disc => disc_rows(menu, p, &mut items),
        M::Video => items = video_rows(p),
        M::Repeat => items = choices::rows(p, Kind::Repeat),
        M::Decoder(id) => items = decoder::prompt(id, p.can_trust_file()),
        M::Size | M::Color => appearance_rows(menu, p, &mut items),
        M::Style | M::Sound | M::Defaults | M::Preferences(_) => return items,
        _ => source_rows(menu, p, &mut items, b.f),
    }
    p.label_bindings(&mut items);
    items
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
        M::Hevc(_) | M::Files => file(menu, p, items, font),
        Help | Guide | About | Updates | M::Diagnostics => {
            help::rows(menu, p, items);
        }
        _ => unreachable!("expected source or help menu"),
    }
}

fn network_rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    match menu {
        M::Playlist => {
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
        M::Servers => {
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

        _ => unreachable!("not a network menu"),
    }
}

fn file(menu: M, p: &Player, items: &mut Vec<Row>, f: &Font) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    match menu {
        M::Hevc(mode) => repair::rows(items, mode, &ui.mend, f),
        M::Files => {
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

        _ => unreachable!("not a file menu"),
    }
}

fn view_rows(b: &Bar, p: &Player, show: bool, items: &mut Vec<Row>) {
    let ui = &p.ui;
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
    view_styles(ui, items);
    items.push(("Full screen    F".into(), Key(K::F), full));
    items.push((
        "Picture in picture    Y".into(),
        Key(K::Y),
        ui.pip.is_some(),
    ));
    let top = b.c.window().is_always_on_top();
    items.push(("Always on top    U".into(), Key(K::U), top));
    items.push(help::statistics(p));
    items.push(("Diagnostics…".into(), Menu(M::Diagnostics), false));
    let prefs = Menu(M::Preferences(preferences::Page::Main));
    items.push(("Preferences…    Ctrl+,".into(), prefs, false));
}

fn view_styles(ui: &Desktop, items: &mut Vec<Row>) {
    for v in Look::ALL {
        items.push((
            format!("{} colours", v.name()),
            SelectLook(v),
            v == ui.history.look,
        ))
    }
    items.push((
        "Accent colour    ›".into(),
        Beside(Side::List(M::Color)),
        false,
    ));
    items.push((
        "Interface size    ›".into(),
        Beside(Side::List(M::Size)),
        false,
    ));
}

fn audio_rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    match menu {
        M::Devices => {
            for (n, label) in [
                (0, "As many as there are speakers"),
                (1, "Mono"),
                (2, "Stereo"),
                (6, "5.1, also for stereo sound"),
                (8, "7.1, also for stereo sound"),
            ] {
                items.push((label.into(), Channels(n), p.audio.wanted() == n));
            }
            items.push(("Default output".into(), Device(None), p.device.is_none()));
            for (i, name) in ui.output_devices.iter().enumerate() {
                let active = p.device.as_ref() == Some(name);
                items.push((name.clone(), Device(Some(i)), active));
            }
        }
        M::Audio => {
            items.push(choices::row(p, Kind::Crossfade));
            let mut item = |s: &str, a| items.push((s.into(), a, false));
            item("Equalizer and effects…    Ctrl+E", Menu(M::Sound));
            item("Volume up", Key(K::Up));
            item("Volume down", Key(K::Down));
            item("Mute", Key(K::M));
            item("Next audio track", CycleAudio);
            item("Output and channels    ›", Beside(Side::List(M::Devices)));
            let count = p.media.as_ref().map_or(0, Playback::audio_tracks);
            if count == 0 {
                item("No audio tracks", Hide)
            }
            for i in 0..count {
                items.push((
                    format!("Audio track {}", i + 1),
                    Audio(i),
                    i == ui.audio_index,
                ))
            }
        }

        _ => unreachable!("not a audio menu"),
    }
}

fn caption_rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    match menu {
        M::Secondary => {
            items.push(("Off".into(), Second(None), ui.sub.second.is_none()));
            for (i, (name, _)) in ui.captions.iter().enumerate() {
                if i != ui.caption {
                    items.push((name.clone(), Second(Some(i)), ui.sub.second == Some(i)))
                }
            }
        }
        M::Find | M::Align => {
            let sync = menu == M::Align;
            let query = &ui.sub.query;
            item(if sync { "Sync cue" } else { "Find" }, Field);
            for (i, (t, _, s)) in p
                .cues
                .iter()
                .enumerate()
                .filter(|(_, c)| editor::matches_all(&c.2, query))
                .take(4096)
            {
                item(
                    &format!("{}   {}", clock(*t), captions::plain(s).replace('\n', " ")),
                    if sync { Sync(i) } else { Jump(i) },
                );
            }
        }
        M::Subtitles => subtitles(p, items),
        _ => unreachable!("not a caption menu"),
    }
}

fn subtitles(p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    item("Appearance…", Menu(M::Style));
    item("Second track    ›", Beside(Side::List(M::Secondary)));
    item("Find text…    F4", Menu(M::Find));
    item("Earlier captions", Key(K::G));
    item("Later captions", Key(K::H));
    item("Previous cue", Key(K::F5));
    item("Next cue", Key(K::F6));
    item("Sync cue to current time…", Menu(M::Align));
    item(
        "Estimate delay from audio",
        Analyze(analysis::Change::Align),
    );
    item("Undo estimated delay", Analyze(analysis::Change::Undo));
    item("Reset timing", ResetTiming);
    item("Load subtitles…", Dialog(D::Subtitle));
    item(if p.cc { "Turn off" } else { "Turn on" }, Key(K::C));
    for (i, (name, _)) in ui.captions.iter().enumerate() {
        items.push((name.clone(), Subtitle(i), p.cc && ui.caption == i))
    }
}

fn disc_rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    match menu {
        M::Chapters => {
            if let Some(m) = p.media.as_ref().filter(|m| !m.chapters.is_empty()) {
                let n = m.chapters.partition_point(|(t, _)| *t <= p.pos);
                for (i, (t, title)) in m.chapters.iter().enumerate() {
                    items.push((format!("{}   {}", clock(*t), title), Chapter(i), i + 1 == n))
                }
            } else {
                item("No chapters", Hide)
            }
        }
        M::Disc => {
            item("Current chapters    ›", Beside(Side::List(M::Chapters)));
            for (i, (name, _, _)) in ui.disc.iter().enumerate() {
                item(name, DiscButton(i))
            }
            for (i, path) in p
                .list
                .iter()
                .enumerate()
                .filter(|(_, p)| p.extension().is_some_and(|e| e == "dvd"))
            {
                item(&filename(path), Track(i))
            }
        }

        _ => unreachable!("not a disc menu"),
    }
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
                items.push((format!("{v}%"), Size(Some(v)), own == Some(v)))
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
    let ui = &p.ui;
    let row = |s: &str, a| (s.to_string(), a, false);
    let mut items = match side {
        Side::Choice(kind) => choices::rows(p, kind),
        Side::Pages => p.page_rows(),
        Side::List(menu) => rows(menu, p, b, false),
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
    };
    p.label_bindings(&mut items);
    items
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
