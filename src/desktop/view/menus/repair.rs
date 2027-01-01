// Per-recording repair commands in File → This file.
use crate::desktop::{
    Action, Menu as M, filename,
    files::Dialog as D,
    mend::{Choice, Mend, Offer, Prompt},
    view::labels::{Row, wrap},
};
use bear_player::RepairDepth::{Auto, Both, Eight, Ten};
use bear_player::font::Font;

pub(super) fn queue() -> Vec<Row> {
    use Action::*;
    let row = |s: &str, action| (s.to_string(), action, false);
    vec![
        row("Open playlist…", Dialog(D::Playlist)),
        row("Save playlist…    Ctrl+S", Dialog(D::Save)),
        row("Playlists and bookmarks…    Ctrl+L", Menu(M::Library)),
        row("Repair queued files…", Repair(Choice::PlanBatch)),
        row("Remove all files", Clear),
    ]
}

pub(super) fn this_file(generation: u64) -> Vec<Row> {
    use Action::*;
    let row = |s: &str, action| (s.to_string(), action, false);
    vec![
        row("File details    Ctrl+I", Details),
        row("Reload    Ctrl+R", Reload),
        row("Repair", Repair(Choice::Start(Auto, generation))),
        row("HEVC repair…", Menu(M::Hevc(Prompt::Choose(generation)))),
        row("Repair with a healthy file…", Dialog(D::Healthy)),
        row("Load subtitles…", Dialog(D::Subtitle)),
    ]
}

fn heading(items: &mut Vec<Row>, text: impl Into<String>) {
    items.push((text.into(), Action::Keep, false))
}

fn button(items: &mut Vec<Row>, text: &str, action: Action) {
    items.push((text.into(), action, false))
}

fn menu(prompt: Prompt) -> Action {
    Action::Menu(M::Hevc(prompt))
}

pub(super) fn activity(page: usize) -> Action {
    menu(Prompt::Activity(page))
}

pub(super) fn rows(items: &mut Vec<Row>, p: Prompt, mend: &Mend, f: &Font) {
    match p {
        Prompt::Choose(id) => choices(items, id),
        Prompt::Offer => {
            if let Some(offer) = &mend.offer {
                additional(items, offer)
            }
        }
        Prompt::Advanced(id) => advanced(items, id),
        Prompt::Activity(page) => progress(items, mend, page, f),
        Prompt::Report(id, i) => report(items, mend, (id, i), f),
        Prompt::Batch(id) => batch(items, mend, id),
        Prompt::Preview(_) => (),
    }
    if items.is_empty() {
        button(items, "Close    Esc", Action::Hide)
    }
}

fn advanced(items: &mut Vec<Row>, id: u64) {
    use bear_player::RepairDepth::{ForceEight, ForceTen};
    heading(items, "Override HEVC bit depth?");
    heading(items, "This can ignore conflicting metadata.");
    heading(items, "A wrong choice can distort the picture.");
    button(items, "Cancel    Esc", Action::Hide);
    let force = |d| Action::Repair(Choice::Start(d, id));
    button(items, "Force 8-bit for this copy", force(ForceEight));
    button(items, "Force 10-bit for this copy", force(ForceTen));
}

fn batch(items: &mut Vec<Row>, mend: &Mend, id: u64) {
    let Some(plan) = mend.plan.as_ref().filter(|p| p.id == id) else {
        return;
    };
    let count = plan.files.len();
    if count == 0 {
        heading(items, "Add local files to the queue first");
    } else {
        heading(items, format!("Repair queued files · {count}"));
        heading(items, "Automatic repair · one file at a time");
        heading(items, "Copies are saved beside the originals.");
        heading(items, "Your queue stays unchanged.");
        let action = Action::Repair(Choice::BeginBatch(id));
        button(items, "Start batch repair", action);
    }
    if plan.skipped > 0 {
        let skipped = plan.skipped;
        heading(items, format!("Skipped {skipped} duplicates or URLs"));
    }
    button(items, "Cancel    Esc", Action::Hide);
}

const PAGE: usize = 12;

fn lines(items: &mut Vec<Row>, font: &Font, text: &str) {
    for part in text.lines() {
        for line in wrap(font, part, 11., 272) {
            heading(items, line)
        }
    }
}

fn progress(items: &mut Vec<Row>, mend: &Mend, page: usize, font: &Font) {
    let history = &mend.activity;
    if mend.busy() {
        let (title, label) = if mend.comparing() {
            ("HEVC preview", "Cancel preview")
        } else {
            ("Repair in progress", "Cancel repair")
        };
        heading(items, title);
        let cancel = Action::Repair(Choice::Cancel(mend.serial));
        button(items, label, cancel);
        if let Some(path) = mend.current() {
            heading(items, filename(path));
        }
    } else if mend.status.is_empty() {
        heading(items, "No repairs this session");
    }
    lines(items, font, &mend.status);
    if let Some(ready) = &mend.ready {
        let preview = menu(Prompt::Preview(ready.id));
        button(items, "Compare 8-bit and 10-bit", preview);
    }
    let done = history.finished.len();
    if done > 0 {
        results(items, mend, page);
    }
    button(items, "Close    Esc", Action::Hide);
}

fn results(items: &mut Vec<Row>, mend: &Mend, page: usize) {
    let history = &mend.activity;
    let count = history.finished.len();
    let first = page.min(count.saturating_sub(1) / PAGE) * PAGE;
    heading(items, "Repair reports");
    if first > 0 {
        button(items, "‹ Previous", activity(page - 1));
    }
    let results = history.finished.iter().enumerate().skip(first);
    for (i, entry) in results.take(PAGE) {
        let name = filename(&history.files[i]);
        let text = format!("{} · {name}", entry.title);
        button(items, &text, menu(Prompt::Report(history.id, i)));
    }
    if first + PAGE < count {
        button(items, "Next ›", activity(page + 1));
    }
}

fn report(items: &mut Vec<Row>, mend: &Mend, key: (u64, usize), f: &Font) {
    let (id, i) = key;
    let history = &mend.activity;
    button(items, "‹ Repair activity", activity(i / PAGE));
    let record = history.finished.get(i).filter(|_| history.id == id);
    let Some(result) = record else {
        return;
    };
    heading(items, &result.title);
    lines(items, f, &history.files[i].to_string_lossy());
    lines(items, f, &result.report);
    button(items, "Close    Esc", Action::Hide);
}

fn additional(items: &mut Vec<Row>, offer: &Offer) {
    let (saved, other) = if offer.other == Ten { (8, 10) } else { (10, 8) };
    let title = format!("Bit depth uncertain · saved {saved}-bit");
    items.push((title, Action::Keep, false));
    items.push((filename(&offer.original), Action::Keep, false));
    let action = Action::Repair(Choice::Also(offer.id));
    items.push((format!("Save {other}-bit copy too"), action, false));
    let compare = Action::Repair(Choice::Compare(offer.id));
    button(items, "Compare 8-bit and 10-bit…", compare);
    button(items, "Repair report…", activity(0));
    button(items, "Keep one copy    Esc", Action::Hide);
}

fn choices(items: &mut Vec<Row>, generation: u64) {
    let title = "Choose bit depth to repair this file";
    items.push((title.into(), Action::Keep, false));
    for (name, depth) in [
        ("Automatic", Auto),
        ("8-bit", Eight),
        ("10-bit", Ten),
        ("Save both if uncertain", Both),
    ] {
        let action = Action::Repair(Choice::Start(depth, generation));
        items.push((name.into(), action, depth == Auto));
    }
    let preview = Action::Repair(Choice::Preview(generation));
    button(items, "Preview 8-bit vs 10-bit…", preview);
    let advanced = menu(Prompt::Advanced(generation));
    button(items, "Advanced override…", advanced);
    button(items, "Cancel    Esc", Action::Hide);
}

#[test]
fn repair_defaults_to_auto_and_keeps_the_displayed_file() {
    let menu = this_file(37);
    let has = |a| matches!(a, Action::Repair(Choice::Start(Auto, 37)));
    assert!(menu.iter().any(|r| has(r.1)));
    let submenu = |a| matches!(a, Action::Menu(M::Hevc(Prompt::Choose(37))));
    assert!(menu.iter().any(|r| submenu(r.1)));
    let mut rows = vec![];
    choices(&mut rows, 37);
    let modes: Vec<_> = rows
        .iter()
        .filter_map(|r| match r.1 {
            Action::Repair(Choice::Start(depth, 37)) => Some((depth, r.2)),
            _ => None,
        })
        .collect();
    let want = [(Auto, true), (Eight, false), (Ten, false), (Both, false)];
    assert_eq!(modes, want);
}

#[test]
fn depth_offer_names_the_recording_and_the_other_depth() {
    let offer = Offer {
        original: "camera.mp4".into(),
        primary: "camera (repaired).mp4".into(),
        other: Ten,
        id: 42,
    };
    let mut items = vec![];
    additional(&mut items, &offer);
    assert_eq!(items[1].0, "camera.mp4");
    assert!(items[2].0.contains("10-bit"));
    assert!(matches!(items[2].1, Action::Repair(Choice::Also(42))));
    assert!(matches!(items[3].1, Action::Repair(Choice::Compare(42))));
    assert!(matches!(items.last().unwrap().1, Action::Hide));
}

#[test]
fn overriding_metadata_requires_a_separate_warning() {
    use bear_player::RepairDepth::{ForceEight, ForceTen};
    let mut items = vec![];
    choices(&mut items, 9);
    let has = |row: &Row| matches!(row.1, Action::Repair(Choice::Preview(9)));
    assert!(items.iter().any(has));
    let force = |row: &Row| {
        let Action::Repair(Choice::Start(d, 9)) = row.1 else {
            return false;
        };
        matches!(d, ForceEight | ForceTen)
    };
    assert!(!items.iter().any(force));
    items.clear();
    advanced(&mut items, 9);
    assert!(items[1].0.contains("metadata"));
    assert!(items[2].0.contains("distort"));
    assert!(matches!(items[3].1, Action::Hide));
    assert!(items[4..].iter().all(force));
}
