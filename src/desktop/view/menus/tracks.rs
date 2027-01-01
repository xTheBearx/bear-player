//! Audio and caption tracks, output devices and disc chapters.
use super::*;

fn device_rows(p: &Player, items: &mut Vec<Row>) {
    channels(p, items);
    for (i, name) in p.ui.output_devices.iter().enumerate() {
        let active = p.device.as_ref() == Some(name);
        items.push((name.clone(), Device(Some(i)), active));
    }
}

pub(super) fn channels(p: &Player, items: &mut Vec<Row>) {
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
}

pub(super) fn audio_rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    match menu {
        M::Devices => device_rows(p, items),
        M::Audio => {
            audio_commands(p, items);
            let count = p.media.as_ref().map_or(0, Playback::audio_tracks);
            if count == 0 {
                items.push(("No audio tracks".into(), Hide, false))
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

pub(super) fn audio_commands(p: &Player, items: &mut Vec<Row>) {
    items.push(choices::row(p, Kind::Crossfade));
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    item("Equalizer and effects…    Ctrl+E", Menu(M::Sound));
    item("Volume up", Key(K::Up));
    item("Volume down", Key(K::Down));
    item("Mute", Key(K::M));
    item("Next audio track", CycleAudio);
    item("Output and channels    ›", Beside(Side::List(M::Devices)));
}

fn secondary_rows(ui: &Desktop, items: &mut Vec<Row>) {
    items.push(("Off".into(), Second(None), ui.sub.second.is_none()));
    for (i, (name, _)) in ui.captions.iter().enumerate() {
        if i != ui.caption {
            items.push((name.clone(), Second(Some(i)), ui.sub.second == Some(i)))
        }
    }
}

pub(super) fn caption_rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    match menu {
        M::Secondary => secondary_rows(ui, items),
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
    caption_commands(p, items);
    for (i, (name, _)) in ui.captions.iter().enumerate() {
        items.push((name.clone(), Subtitle(i), p.cc && ui.caption == i))
    }
}

pub(super) fn caption_commands(p: &Player, items: &mut Vec<Row>) {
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
}

fn chapter_rows(p: &Player, items: &mut Vec<Row>) {
    if let Some(m) = p.media.as_ref().filter(|m| !m.source.chapters.is_empty()) {
        let n = m.source.chapters.partition_point(|(t, _)| *t <= p.pos);
        for (i, (t, title)) in m.source.chapters.iter().enumerate() {
            items.push((format!("{}   {}", clock(*t), title), Chapter(i), i + 1 == n))
        }
    } else {
        items.push(("No chapters".into(), Hide, false));
    }
}

pub(super) fn disc_rows(menu: M, p: &Player, items: &mut Vec<Row>) {
    let ui = &p.ui;
    let mut item = |s: &str, a| items.push((s.into(), a, false));
    match menu {
        M::Chapters => chapter_rows(p, items),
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

#[test]
fn secondary_choices_skip_primary_but_keep_original_track_indices() {
    let mut ui = Desktop {
        captions: vec![("French".into(), vec![]), ("Spanish".into(), vec![])],
        caption: 0,
        ..Desktop::default()
    };
    ui.sub.second = Some(1);
    let mut items = Vec::new();
    secondary_rows(&ui, &mut items);
    assert_eq!(items.len(), 2);
    assert!(matches!(items[0].1, Second(None)) && !items[0].2);
    assert!(matches!(items[1].1, Second(Some(1))) && items[1].2);
    assert_eq!(items[1].0, "Spanish");
}
