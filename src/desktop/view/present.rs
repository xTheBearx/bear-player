//! Compose the frame and publish the hit targets for the next input pass.

use super::controls::tall;
use super::*;

pub(in crate::desktop) fn present(
    surface: &mut Surface,
    c: &mut WindowCanvas,
    f: &Font,
    p: &mut Player,
) -> Result<(), String> {
    let (w, h) = zoom::size(c)?;
    if w < 100 || h < 100 {
        return Ok(());
    }
    c.set_draw_color(BG);
    c.clear();
    let menu_changed = p.ui.menu == Some(super::Menu::Disc)
        && p.ui.disc_picture.as_mut().is_some_and(|pic| pic.tick());
    p.ui.pills[0].aim(p.ui.layout as usize);
    p.ui.pills[1].aim(p.sound.fine as usize);
    p.ui.pills[2].aim(p.sound.dynamics);
    let ui = &p.ui;
    let full = ui.full;
    // Controls over a picture are dark in either look.
    let theme = if full {
        look::floating(ui.history.accent)
    } else {
        ui.history.look.theme(ui.history.accent)
    };
    let accent = theme.accent;
    let hidden = ui.hidden || full;
    let top = if hidden { 0 } else { 56 };
    let bottom = if hidden { h } else { h - 112 };
    let show = !hidden && (!ui.collapsed || ui.facts);
    let compact = ui.layout == Layout::Compact && show;
    let side = if show && ui.layout == Layout::Split {
        300
    } else {
        0
    };
    let vh = if compact {
        ((bottom - top) / 3).max(110)
    } else {
        bottom - top
    };
    let film = rect(0, top, w - side, vh);
    c.set_viewport(zoom::area(film));
    let bar = floating_bar(w, h);
    let lift = if full && !ui.hidden { h - bar.y() } else { 0 };
    stage(surface, c, f, p, w - side, vh, lift, theme)?;
    if std::mem::take(&mut surface.failed) {
        // The program does not work here. SDL can still do its part.
        p.ui.card = bear_player::Card::Fixed;
        surface.program = None;
        if let Some(m) = &mut p.media {
            m.keep_planes(p.ui.card)
        }
        stage(surface, c, f, p, w - side, vh, lift, theme)?
    }
    c.set_viewport(None);
    p.ui.film = Some(film);
    p.ui.covers.clear();
    let ui = &p.ui;
    let mut b = Bar {
        c,
        f,
        buttons: vec![],
        covers: vec![],
        head: None,
        offset: ui.offset,
        mouse: ui.mouse,
        theme,
    };
    // A question about a playlist has to be seen.
    if ui.hidden && ui.menu != Some(Menu::Playlist) {
        b.changed_volume(w, p);
        p.ui.buttons.clear();
        p.ui.titles.clear();
        c.present();
        return Ok(());
    }
    let (mut places, mut titles) = (vec![], vec![]);
    let mut scroll = ui.scroll;
    let track;
    if full {
        scroll = b.floating(w, h, p);
        b.changed_volume(w, p);
        let seek = b.buttons.iter().find(|b| matches!(b.1, Action::Seek));
        track = seek.map_or((0, 1, 0), |(r, _)| {
            (r.x() + 8, r.width() as i32 - 16, r.y())
        });
        places.extend(TITLES.map(|(menu, _)| (menu, 16)));
        places.push((super::Menu::Main, 16))
    } else {
        fill(b.c, rect(0, 0, w, 56), theme.chrome);
        look::line(b.c, (0, 27), (w, 27), theme.edge);
        look::line(b.c, (0, 55), (w, 55), theme.edge);
        let mut x = 4;
        let open = ui.menu.map(home);
        for (menu, name) in TITLES {
            let r = rect(x, 1, measure(f, name, TEXT) + 18, 26);
            places.push((menu, x));
            titles.push((r, menu));
            if open == Some(menu) {
                fill(b.c, r, theme.selection)
            } else if r.contains_point(ui.mouse) {
                fill(b.c, r, theme.hover)
            }
            label(b.c, f, name, x + 9, 18, TEXT, theme.ink, r.width() as i32);
            x += r.width() as i32;
            b.buttons.push((r, Action::Menu(menu)))
        }
        if let Some(path) = p.list.get(p.idx) {
            let name = filename(path);
            let n = measure(f, &name, TEXT).min(w - x - 40);
            label(b.c, f, &name, w - n - 12, 18, TEXT, theme.name, n + 4)
        }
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
            w - n,
            28,
            Icon::Details,
            "Details",
            Action::Details,
            ui.facts,
        );
        let n = n + measure(f, "Queue", TEXT) + 40;
        let queue = show && !ui.facts;
        b.tab(w - n, 28, Icon::Queue, "Queue", Action::ToggleQueue, queue);
        if show {
            let (x, y, width) = if compact {
                (0, top + vh, w)
            } else {
                (w - 300, top, 300)
            };
            fill(b.c, rect(x, y, width, bottom - y), theme.panel);
            if compact {
                look::line(b.c, (x, y), (x + width, y), theme.edge)
            } else {
                look::line(b.c, (x, y), (x, bottom), theme.edge)
            }
            if ui.facts {
                scroll = b.details(x, y, width, bottom - y, p)
            } else {
                b.queue(x, y, width, bottom, p)
            }
        }
        fill(b.c, rect(0, bottom, w, 112), theme.chrome);
        look::line(b.c, (0, bottom), (w, bottom), theme.edge);
        look::line(b.c, (0, bottom + 84), (w, bottom + 84), theme.edge);
        track = (20, w - 40, bottom);
        b.position(track, p);
        let mut x = 14;
        let play = if p.playing { Icon::Pause } else { Icon::Play };
        for (icon, key, active) in [
            (Icon::Previous, K::P, false),
            (play, K::Space, false),
            (Icon::Next, K::N, false),
            (Icon::Stop, K::S, false),
            (Icon::Shuffle, K::X, ui.shuffle),
            (Icon::Repeat, K::R, p.repeat || ui.repeat_all),
        ] {
            let size = if key == K::Space { 40 } else { 32 };
            if key == K::X {
                look::line(b.c, (x + 5, bottom + 42), (x + 5, bottom + 66), theme.edge);
                x += 12
            }
            let r = rect(x, bottom + 54 - size / 2, size, size);
            b.flat(r, icon, Action::Key(key), active);
            if key == K::R && p.repeat {
                label(b.c, f, "1", x + 25, bottom + 66, 10., theme.on_chip, 8)
            }
            x += size + 2
        }
        b.captions(rect(x, bottom + 38, 32, 32), p);
        x += 44;
        let (now, end) = time(p);
        let time = format!("{now} / {end}");
        label(b.c, f, &time, x, bottom + 59, 14., theme.ink, w - 200 - x);
        let r = rect(w - 46, bottom + 38, 32, 32);
        b.flat(r, Icon::Full, Action::Key(K::F), false);
        b.volume(w - 190, bottom + 54, 92, p);
        let status = status(p);
        let mut parts = vec![];
        if let Some(d) = p.loader.details() {
            let short = |s: &String| s.split(" (").next().unwrap_or_default().to_string();
            parts.extend(d.summary.iter().map(short))
        }
        if p.media.as_ref().is_some_and(|m| m.audio_tracks() > 1) {
            parts.push(format!("Track {}", ui.audio_index + 1))
        }
        if p.delay.abs() > 0.01 {
            parts.push(format!("Captions {:+.1} s", p.delay))
        }
        if p.speed != 1. {
            parts.push(format!("{:.2}×", p.speed))
        }
        if p.diagnostics {
            parts.clear()
        }
        parts.push(VERSION.into());
        let mut end = w - 8;
        for part in parts.iter().rev() {
            let n = measure(f, part, TEXT);
            if end - n < w / 2 {
                break;
            }
            label(
                b.c,
                f,
                part,
                end - n - 8,
                bottom + 103,
                TEXT,
                theme.muted,
                n + 4,
            );
            end -= n + 17;
            look::line(b.c, (end, bottom + 90), (end, bottom + 106), theme.edge)
        }
        label(
            b.c,
            f,
            &status,
            14,
            bottom + 103,
            TEXT,
            if notable(p) { theme.warn } else { theme.muted },
            end - 22,
        );
    }
    let below = if full { 62 } else { 28 };
    // Pictures of other positions stand on the seek bar.
    let floor = if full { track.2 - 6 } else { bottom };
    if let Some(tile) = &ui.capture.tile
        && w >= 260
        && h >= 300
    {
        let x = (ui.mouse.0 - 112).clamp(8, w - 232);
        let creator = b.c.texture_creator();
        let mut tex = creator
            .create_texture_streaming(PixelFormatEnum::RGB24, 224, 126)
            .map_err(|e| e.to_string())?;
        upload(&mut tex, &tile.data, 224 * 3)?;
        fill(b.c, rect(x - 3, floor - 160, 230, 156), theme.panel);
        look::frame(b.c, rect(x - 4, floor - 161, 232, 158), theme.edge);
        let place = rect(x, floor - 157, 224, 126);
        b.c.copy(&tex, None, zoom::area(place))?;
        label(
            b.c,
            f,
            &clock(tile.time),
            x + 92,
            floor - 13,
            TEXT,
            theme.ink,
            144,
        );
    }
    if let Some(menu) = ui.menu {
        use Action::*;
        use dials::{Dial, Side};
        use files::Dialog as D;
        let mut items = Vec::<(String, Action, bool)>::new();
        let mut item = |s: &str, a| items.push((s.into(), a, false));
        let x = match menu {
            super::Menu::Main => {
                for (menu, name) in TITLES {
                    item(&format!("{name}    ›"), Menu(menu))
                }
                0
            }
            super::Menu::Tabs => {
                let shown = ui.lib.place();
                for (i, (name, n)) in ui.lib.tabs(p.list.len()).into_iter().enumerate() {
                    let row = format!("{name}    {}", queue::files(n));
                    items.push((row, Tab(Some(i)), i == shown))
                }
                items.push((String::new(), Keep, false));
                items.push(("New queue    Ctrl+T".into(), Tab(None), false));
                0
            }
            super::Menu::AddTo => {
                item("Files…    Ctrl+A", Dialog(D::Add));
                item("Folder…", Dialog(D::AddFolder));
                item("Network address…", AddAddress);
                0
            }
            super::Menu::Library => {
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
                0
            }
            super::Menu::Saved => {
                if ui.lib.saved.is_empty() {
                    item("No saved playlists", Hide)
                }
                for (i, p) in ui.lib.saved.iter().enumerate() {
                    item(&filename(p), Saved(i))
                }
                w - 332
            }
            super::Menu::Marks => {
                if ui.lib.marks.is_empty() {
                    item("No bookmarks", Hide)
                }
                for (i, (name, _, t)) in ui.lib.marks.iter().enumerate() {
                    item(&format!("{}  {}", clock(*t), name), Mark(i))
                }
                w - 332
            }
            super::Menu::Search => {
                item(&format!("Filter   {}_", ui.lib.query), Hide);
                item("Enter to apply · Escape to clear", Hide);
                12
            }
            super::Menu::Name | super::Menu::Bookmark => {
                item(
                    &format!("Name    {}_", ui.lib.input),
                    Store(menu == super::Menu::Bookmark),
                );
                item("Save    Enter", Store(menu == super::Menu::Bookmark));
                w - 332
            }
            super::Menu::Playlist => {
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
                titles.clear();
                0
            }
            super::Menu::Network => {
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
                    Menu(super::Menu::Network),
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
                94
            }
            super::Menu::Servers => {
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
                94
            }
            super::Menu::Defaults => {
                b.defaults(w, h, &ui.defaults);
                // It covers the menu bar.
                titles.clear();
                (p.ui.buttons, p.ui.titles) = (b.buttons, titles);
                b.c.present();
                return Ok(());
            }
            super::Menu::Updates => {
                item(concat!("Installed   ", env!("CARGO_PKG_VERSION")), Hide);
                item(&ui.updates.message, Hide);
                if ui.updates.tag().is_some() {
                    item("Open installer and quit", InstallUpdate);
                }
                if !ui.updates.busy() {
                    item("Check again", CheckUpdate);
                }
                item("Close    Esc", Hide);
                94
            }
            super::Menu::Files => {
                item("Open files…    Ctrl+O", Dialog(D::Open));
                item("Open folder…    Ctrl+D", Dialog(D::Folder));
                item("Add files to the queue…    Ctrl+A", Dialog(D::Add));
                item("Open from    ›", Beside(Side::From));
                item("", Keep);
                item("This file    ›", Beside(Side::This));
                item("Queue and playlists    ›", Beside(Side::Lists));
                item("", Keep);
                item("Default apps…", Menu(super::Menu::Defaults));
                item("Check for updates…", CheckUpdate);
                items.push((
                    "Scan before playback".into(),
                    Scan,
                    crate::antivirus::enabled(),
                ));
                0
            }
            super::Menu::View => {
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
                items.push(("Accent colour…".into(), Menu(super::Menu::Color), false));
                items.push(("Interface size…".into(), Menu(super::Menu::Size), false));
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
                0
            }
            super::Menu::Play => {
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
                item("Chapters…    J", Menu(super::Menu::Chapters));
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
                0
            }
            super::Menu::Continue => {
                for (i, (path, time)) in ui.history.recent.iter().enumerate().filter(|v| v.1.1 > 0.)
                {
                    item(
                        &format!("{}    {}", filename(path), clock(*time)),
                        Recent(i),
                    );
                }
                if !ui.history.recent.iter().any(|v| v.1 > 0.) {
                    item("No unfinished tracks", Hide)
                }
                163
            }
            super::Menu::Recent => {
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
                    items.push((
                        "Continue watching…".into(),
                        Menu(super::Menu::Continue),
                        false,
                    ));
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
                0
            }
            super::Menu::Sound => {
                let x = places.iter().find(|p| p.0 == super::Menu::Audio);
                let x = x.map_or(0, |p| p.1).min(w - 488);
                // The controls below stay in use.
                b.buttons.push((rect(0, 0, w, floor), Hide));
                b.sound(x, below, h, p);
                p.ui.scroll = scroll;
                p.ui.offset = b.offset;
                p.ui.track = track;
                (p.ui.buttons, p.ui.titles) = (b.buttons, titles);
                b.c.present();
                return Ok(());
            }
            super::Menu::Devices => {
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
                w - 332
            }
            super::Menu::Audio => {
                item(&format!("Crossfade    {} s    Z", p.fade), Key(K::Z));
                item("Equalizer and effects…", Menu(super::Menu::Sound));
                item("Output and channels…", Menu(super::Menu::Devices));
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
                w - 332
            }
            super::Menu::Style => {
                for (name, setting) in ui.sub.settings() {
                    item(&name, Style(setting))
                }
                w - 332
            }
            super::Menu::Secondary => {
                item("Off", Second(None));
                for (i, (name, _)) in ui.captions.iter().enumerate() {
                    if i != ui.caption {
                        items.push((name.clone(), Second(Some(i)), ui.sub.second == Some(i)))
                    }
                }
                w - 332
            }
            super::Menu::Find | super::Menu::Align => {
                let sync = menu == super::Menu::Align;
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
                w - 332
            }
            super::Menu::Subtitles => {
                item("Appearance…", Menu(super::Menu::Style));
                item("Second track…", Menu(super::Menu::Secondary));
                item("Find text…    F4", Menu(super::Menu::Find));
                item("Sync cue to current time…", Menu(super::Menu::Align));
                item("Load subtitles…", Dialog(D::Subtitle));
                item(if p.cc { "Turn off" } else { "Turn on" }, Key(K::C));
                for (i, (name, _)) in ui.captions.iter().enumerate() {
                    items.push((name.clone(), Subtitle(i), p.cc && ui.caption == i))
                }
                w - 332
            }
            super::Menu::Chapters => {
                if let Some(m) = p.media.as_ref().filter(|m| !m.chapters.is_empty()) {
                    let n = m.chapters.partition_point(|(t, _)| *t <= p.pos);
                    for (i, (t, title)) in m.chapters.iter().enumerate() {
                        items.push((format!("{}   {}", clock(*t), title), Chapter(i), i + 1 == n))
                    }
                } else {
                    item("No chapters", Hide)
                }
                w - 332
            }
            super::Menu::Disc => {
                item("Current chapters", Menu(super::Menu::Chapters));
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
                w - 332
            }
            super::Menu::Video => {
                if p.list
                    .get(p.idx)
                    .is_some_and(|p| p.extension().is_some_and(|e| e == "dvd"))
                {
                    item("DVD menu…", Menu(super::Menu::Disc))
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
                w - 332
            }
            super::Menu::Size => {
                let own = ui.history.size;
                items.push(("As the desktop".into(), Size(None), own.is_none()));
                for v in zoom::SIZES {
                    items.push((format!("{v}%"), Size(Some(v)), own == Some(v)))
                }
                w - 332
            }
            super::Menu::Color => {
                items.push(("Blue".into(), Accent(None), ui.history.accent.is_none()));
                for (i, s) in ["Amber", "Mint", "Sky", "Violet", "Rose", "Lime"]
                    .iter()
                    .enumerate()
                {
                    items.push((s.to_string(), Accent(Some(i)), Some(i) == ui.history.accent))
                }
                w - 332
            }
        };
        use super::Menu as M;
        if full && TITLES.iter().any(|t| t.0 == menu) {
            items.insert(0, ("‹ Menu".into(), Menu(M::Main), false))
        }
        let home = home(menu);
        let home = places.iter().find(|p| p.0 == home).map(|p| p.1);
        let tallness = items.iter().enumerate().map(|(i, r)| tall(r, i == 0));
        let tallness = tallness.sum::<i32>() + 8;
        let own = queue::owns(menu, ui);
        let [left, top, wide] = queue::place(menu, b.head, (w, h), tallness);
        let (x, y) = match home {
            _ if menu == M::Playlist => (((w - 358) / 2).max(0), ((h - tallness) / 2).max(0)),
            _ if own => (left, top),
            Some(x) => (x.min(w - 326), below),
            None if menu == M::Disc => (x, 54),
            None => (w - 326, 90),
        };
        let room = h - y - 14;
        // How many rows from there on have a place.
        let fit = |from: usize| {
            let mut left = room;
            let rows = items.iter().enumerate().skip(from).take_while(|(i, row)| {
                left -= tall(row, *i == 0);
                left >= 0
            });
            rows.count().max(1)
        };
        let mut page = ui.page.min(items.len().saturating_sub(1));
        while page > 0 && page - 1 + fit(page - 1) >= items.len() {
            page -= 1
        }
        if ui.reveal
            && let Some(focus) = ui.focus
            && let Some(i) = items
                .iter()
                .position(|v| matches!(v.1, Slide(d) if d == focus))
        {
            page = page.min(i);
            while page + fit(page) <= i {
                page += 1
            }
        }
        let rows = fit(page);
        b.buttons.push((rect(0, 0, w, h), Hide));
        if menu == super::Menu::Disc
            && x >= 200
            && h >= 240
            && let Some(pic) = &ui.disc_picture
        {
            let scale =
                ((x - 24) as f64 / pic.width as f64).min((h - 84) as f64 / pic.height as f64);
            let dx = (pic.width as f64 * scale) as i32;
            let dy = (pic.height as f64 * scale) as i32;
            let left = (x - dx) / 2;
            let top = 54 + (h - 54 - dy) / 2;
            fill(b.c, rect(0, 54, x, h - 54), BG);
            let area_for = |[x0, y0, x1, y1]: [usize; 4]| {
                rect(
                    left + (x0 as f64 * scale) as i32,
                    top + (y0 as f64 * scale) as i32,
                    ((x1 - x0) as f64 * scale) as i32,
                    ((y1 - y0) as f64 * scale) as i32,
                )
            };
            let selected = pic
                .buttons
                .iter()
                .find(|bttn| area_for(bttn.1).contains_point(b.mouse))
                .map(|v| v.0);
            if surface.disc.as_ref().map(|p| p.0) != Some(ui.disc_revision) {
                surface.disc = None;
                if let Ok(mut tex) = surface.creator.create_texture_streaming(
                    PixelFormatEnum::RGB24,
                    pic.width as u32,
                    pic.height as u32,
                ) && upload(&mut tex, &pic.composite(selected), pic.width * 3).is_ok()
                {
                    surface.disc = Some((ui.disc_revision, selected, tex));
                }
            } else if let Some((_, old, tex)) = &mut surface.disc
                && (menu_changed || *old != selected)
            {
                if upload(tex, &pic.composite(selected), pic.width * 3).is_ok() {
                    *old = selected;
                } else {
                    surface.disc = None;
                }
            }
            if let Some((_, _, tex)) = &surface.disc
                && b.c
                    .copy(tex, None, zoom::area(rect(left, top, dx, dy)))
                    .is_ok()
            {
                for &(index, bounds) in &pic.buttons {
                    let area = area_for(bounds);
                    let hover = area.contains_point(b.mouse);
                    let color = if hover { accent } else { WHITE };
                    look::frame(b.c, area, color);
                    if hover {
                        let around = rect(
                            area.x() - 1,
                            area.y() - 1,
                            area.width() as i32 + 2,
                            area.height() as i32 + 2,
                        );
                        look::frame(b.c, around, color)
                    }
                    b.buttons.push((area, DiscButton(index)));
                }
            }
        }
        let all = items.len();
        let wide = match menu {
            M::Playlist => 358.min(w),
            _ if own => wide,
            M::Files => 298,
            _ => 318,
        };
        let mut parent = None;
        let area = b.sheet(
            (x, y, wide),
            &items[page..(page + rows).min(all)],
            page == 0,
            p,
        );
        if matches!(menu, M::Files | M::Library)
            && let Some(side) = ui.beside.open
        {
            let row = b.buttons.iter().rev();
            parent = row
                .clone()
                .find(|v| matches!(v.1, Beside(s) if s == side))
                .map(|v| v.0)
        }
        let bar = rect(area.right() - 7, y + 4, 5, area.height() as i32 - 8);
        b.scrollbar(bar, page, rows, all);
        let beside = parent.zip(ui.beside.open).map(|(row_area, side)| {
            let row = |s: &str, a| (s.to_string(), a, false);
            let items = match side {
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
            };
            let tall = items.iter().enumerate().map(|(i, r)| tall(r, i == 0));
            let y = (row_area.y() - 5).min(h - 14 - tall.sum::<i32>());
            // The menu of the queue stands at the right edge of the window.
            let x = if menu == M::Library {
                area.x() - 289
            } else {
                area.right() - 1
            };
            b.sheet((x, y, 290), &items, true, p)
        });
        p.ui.beside.areas = Some((area, beside));
        p.ui.long = rows < all;
        p.ui.reveal = false;
        p.ui.page = page;
    }
    p.ui.scroll = scroll;
    p.ui.offset = b.offset;
    p.ui.track = track;
    (p.ui.buttons, p.ui.titles) = (b.buttons, titles);
    p.ui.covers = b.covers;
    b.c.present();
    Ok(())
}
