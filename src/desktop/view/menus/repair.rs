// Per-recording repair commands in File → This file.
use super::mend::{Choice, Mend, Offer, Prompt};
use super::{Action, D, M, Row, filename};
use bear_player::RepairDepth::{Auto, Both, Eight, Ten};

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

pub(super) fn rows(items: &mut Vec<Row>, prompt: Prompt, mend: &Mend) {
    match prompt {
        Prompt::Choose(id) => choices(items, id),
        Prompt::Offer => {
            if let Some(offer) = &mend.offer {
                additional(items, offer)
            }
        }
    }
}

fn additional(items: &mut Vec<Row>, offer: &Offer) {
    let (saved, other) = if offer.other == Ten { (8, 10) } else { (10, 8) };
    let title = format!("Bit depth uncertain · saved {saved}-bit");
    items.push((title, Action::Keep, false));
    items.push((filename(&offer.original), Action::Keep, false));
    let action = Action::Repair(Choice::Also(offer.id));
    items.push((format!("Save {other}-bit copy too"), action, false));
    items.push(("Keep one copy    Esc".into(), Action::Hide, false));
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
    items.push(("Cancel    Esc".into(), Action::Hide, false));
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
    assert!(matches!(items[3].1, Action::Hide));
}
