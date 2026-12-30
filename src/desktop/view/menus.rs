//! Build each popup's rows without depending on menu placement or scrolling.
use super::Menu as M;
use super::*;
use Action::*;
use dials::{Dial, Side};
use files::Dialog as D;

pub(super) type Row = (String, Action, bool);

pub(super) fn rows(menu: M, p: &Player, b: &Bar, show: bool) -> Vec<Row> {
    let mut items = vec![];
    match menu {
        M::Main
        | M::Tabs
        | M::AddTo
        | M::Library
        | M::Saved
        | M::Marks
        | M::Search
        | M::Name
        | M::Bookmark => library_rows(menu, p, &mut items),
        M::Playlist | M::Network | M::Servers => network_rows(menu, p, &mut items),
        M::Updates | M::Files => file_rows(menu, p, &mut items),
        M::View => view_rows(b, p, show, &mut items),
        M::Play => play_rows(p, &mut items),
        M::Recent | M::Continue => recent_rows(menu, p, &mut items),
        M::Devices | M::Audio => audio_rows(menu, p, &mut items),
        M::Style | M::Secondary | M::Find | M::Align | M::Subtitles => {
            caption_rows(menu, p, &mut items)
        }
        M::Chapters | M::Disc => disc_rows(menu, p, &mut items),
        M::Video => video_rows(p, &mut items),
        M::Size | M::Color => appearance_rows(menu, p, &mut items),
        M::Sound | M::Defaults => return items,
    }
    if p.ui.full && TITLES.iter().any(|t| t.0 == menu) {
        items.insert(0, ("‹ Menu".into(), Menu(M::Main), false))
    }
    items
}

fn library_rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    match menu {
        M::Main => {
            for (menu, name) in TITLES {
                item(&format!("{name}    ›"), Menu(menu))
            }
        }
        M::Tabs => {
            let shown = ui.lib.place();
            for (i, (name, n)) in ui.lib.tabs(p.list.len()).into_iter().enumerate() {
                let row = format!("{name}    {}", queue::files(n));
                items.push((row, Tab(Some(i)), i == shown))
            }
            items.push((String::new(), Keep, false));
            items.push(("New queue    Ctrl+T".into(), Tab(None), false));
        }
        M::AddTo => {
            item("Files…    Ctrl+A", Dialog(D::Add));
            item("Folder…", Dialog(D::AddFolder));
            item("Network address…", AddAddress);
        }
        M::Library => {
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

        _ => unreachable!("not a library menu"),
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
            let tail = ui
                .url
                .chars()
                .rev()
                .take(34)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<String>();
            item(
                if tail.is_empty() {
                    "Type or paste URL    Ctrl+V"
                } else {
                    "Network address"
                },
                Menu(M::Network),
            );
            item(&format!("{tail}_"), Connect(false));
            item(
                if ui.append {
                    "Add to the queue     Enter"
                } else {
                    "Open media     Enter"
                },
                Connect(false),
            );
            item("Live radio     Ctrl+Enter", Connect(true));
            item(
                &format!("Receive buffer    {} KiB", [256, 1024, 4096, 64][ui.buffer]),
                Buffer,
            );
            item("Cancel    Esc", Hide);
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

fn file_rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    match menu {
        M::Updates => {
            item(concat!("Installed   ", env!("CARGO_PKG_VERSION")), Hide);
            item(&ui.updates.message, Hide);
            if ui.updates.tag().is_some() {
                item("Open installer and quit", InstallUpdate);
            }
            if !ui.updates.busy() {
                item("Check again", CheckUpdate);
            }
            item("Close    Esc", Hide);
        }
        M::Files => {
            item("Open files…    Ctrl+O", Dialog(D::Open));
            item("Open folder…    Ctrl+D", Dialog(D::Folder));
            item("Add files to the queue…    Ctrl+A", Dialog(D::Add));
            item("Open from    ›", Beside(Side::From));
            item("", Keep);
            item("This file    ›", Beside(Side::This));
            item("Queue and playlists    ›", Beside(Side::Lists));
            item("", Keep);
            item("Default apps…", Menu(M::Defaults));
            item("Check for updates…", CheckUpdate);
            items.push((
                "Scan before playback".into(),
                Scan,
                crate::antivirus::enabled(),
            ));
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
    for v in Look::ALL {
        items.push((
            format!("{} colours", v.name()),
            SelectLook(v),
            v == ui.history.look,
        ))
    }
    items.push(("Accent colour…".into(), Menu(M::Color), false));
    items.push(("Interface size…".into(), Menu(M::Size), false));
    items.push(("Full screen    F".into(), Key(K::F), full));
    items.push((
        "Picture in picture    Y".into(),
        Key(K::Y),
        ui.pip.is_some(),
    ));
    let top = b.c.window().is_always_on_top();
    items.push(("Always on top    U".into(), Key(K::U), top));
    items.push((
        "Playback statistics    F3".into(),
        Key(K::F3),
        p.diagnostics,
    ));
}

fn play_rows(p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    item(
        if p.playing {
            "Pause    Space"
        } else {
            "Play    Space"
        },
        Key(K::Space),
    );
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

fn recent_rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    match menu {
        M::Continue => {
            for (i, (path, time)) in ui.history.recent.iter().enumerate().filter(|v| v.1.1 > 0.) {
                item(
                    &format!("{}    {}", filename(path), clock(*time)),
                    Recent(i),
                );
            }
            if !ui.history.recent.iter().any(|v| v.1 > 0.) {
                item("No unfinished tracks", Hide)
            }
        }
        M::Recent => {
            let keep = ui.history.keep;
            items.push((
                "Remember recently played files".into(),
                Remember(!keep),
                keep,
            ));
            if keep {
                for (i, (name, time)) in ui.history.recent.iter().enumerate() {
                    items.push((
                        format!("{}    {}", filename(name), clock(*time)),
                        Recent(i),
                        false,
                    ))
                }
                items.push(("Continue watching…".into(), Menu(M::Continue), false));
                items.push(("Clear the list".into(), Forget, false))
            } else {
                items.push(("No list is kept while this is off".into(), Hide, false));
                if ui.history.leftover {
                    items.push((
                        "Delete the list of an earlier version".into(),
                        Forget,
                        false,
                    ))
                }
            }
        }

        _ => unreachable!("not a recent menu"),
    }
}

fn audio_rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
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
            item(&format!("Crossfade    {} s    Z", p.fade), Key(K::Z));
            item("Equalizer and effects…", Menu(M::Sound));
            item("Output and channels…", Menu(M::Devices));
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
        M::Style => {
            for (name, setting) in ui.sub.settings() {
                item(&name, Style(setting))
            }
        }
        M::Secondary => {
            item("Off", Second(None));
            for (i, (name, _)) in ui.captions.iter().enumerate() {
                if i != ui.caption {
                    items.push((name.clone(), Second(Some(i)), ui.sub.second == Some(i)))
                }
            }
        }
        M::Find | M::Align => {
            let sync = menu == M::Align;
            let query = ui.sub.query.to_lowercase();
            item(
                &format!(
                    "{}   {}_",
                    if sync { "Sync cue" } else { "Find" },
                    ui.sub.query
                ),
                Hide,
            );
            for (i, (t, _, s)) in p
                .cues
                .iter()
                .enumerate()
                .filter(|(_, c)| c.2.to_lowercase().contains(&query))
                .take(4096)
            {
                item(
                    &format!("{}   {}", clock(*t), captions::plain(s).replace('\n', " ")),
                    if sync { Sync(i) } else { Jump(i) },
                );
            }
        }
        M::Subtitles => {
            item("Appearance…", Menu(M::Style));
            item("Second track…", Menu(M::Secondary));
            item("Find text…    F4", Menu(M::Find));
            item("Sync cue to current time…", Menu(M::Align));
            item("Load subtitles…", Dialog(D::Subtitle));
            item(if p.cc { "Turn off" } else { "Turn on" }, Key(K::C));
            for (i, (name, _)) in ui.captions.iter().enumerate() {
                items.push((name.clone(), Subtitle(i), p.cc && ui.caption == i))
            }
        }

        _ => unreachable!("not a caption menu"),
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
            item("Current chapters", Menu(M::Chapters));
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

fn video_rows(p: &Player, items: &mut Vec<Row>) {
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
    item("Frame inspector    F10", Key(K::F10));
    item("Save frame PNG    F8", Key(K::F8));
    item("Save contact sheet    F9", Key(K::F9));
    item(
        &format!("Slideshow    {} s    I", p.loader.seconds()),
        Key(K::I),
    );
    item("Picture", Keep);
    items.extend(ui.picture.menu());
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    item(
        &format!("Deinterlace    {}    D", ui.adaptive.name()),
        Key(K::D),
    );
    item("Zoom", Slide(Dial::Zoom));
    for (i, name) in ["Brightness", "Contrast", "Saturation", "Gamma"]
        .into_iter()
        .enumerate()
    {
        item(name, Slide(Dial::Tone(i)))
    }
    item("Reset picture", Adjust(picture::Adjustment::Reset));
    if ui.card != bear_player::Card::Nothing {
        item("Graphics card", Keep);
        items.push(("Colours on the graphics card".into(), Card, ui.history.card));
        items.push(decode_option(
            crate::engine::isolated::enabled(),
            ui.history.decode,
        ))
    }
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

pub(super) fn side_rows(side: Side, ui: &Desktop) -> Vec<Row> {
    let row = |s: &str, a| (s.to_string(), a, false);
    match side {
        Side::From => vec![
            row("Network address…    Ctrl+N", Menu(M::Network)),
            row("Local media servers…", Browse(None)),
        ],
        Side::This => vec![
            row("File details    Ctrl+I", Details),
            row("Reload    Ctrl+R", Reload),
            row("Repair", Repair),
            row("Repair with a healthy file…", Dialog(D::Healthy)),
            row("Load subtitles…", Dialog(D::Subtitle)),
        ],
        Side::Lists => vec![
            row("Open playlist…", Dialog(D::Playlist)),
            row("Save playlist…    Ctrl+S", Dialog(D::Save)),
            row("Playlists and bookmarks…    Ctrl+L", Menu(M::Library)),
            row("Remove all files", Clear),
        ],
        Side::Sort => {
            let mut all = vec![
                row("Sort by name", Sort(0)),
                row("Sort in episode order", Sort(1)),
                row("Group by file type", Sort(2)),
                row("Reverse the order", Sort(3)),
                row("Show", Keep),
            ];
            let kinds = library::FILTERS.iter().enumerate();
            all.extend(kinds.map(|(i, s)| (s.to_string(), Filter(i), ui.lib.filter == i)));
            all
        }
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
