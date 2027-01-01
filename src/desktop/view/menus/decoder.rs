//! Offer a temporary decoder choice without changing GPU colour conversion.
use crate::desktop::{Action, view::labels::Row};
use Action::{CancelDecoder, Card, Consent, Decode, Keep};

const SCANNING: &str = "Hardware decoding is off while scanning";

fn row(text: &str, action: Action, checked: bool) -> Row {
    (text.into(), action, checked)
}

pub(super) fn append(items: &mut Vec<Row>, gpu: bool, colour: bool, on: bool) {
    // A session grant remains revocable on photos and after GPU loss.
    if gpu || on {
        items.push(row("Graphics card", Keep, false));
        if gpu {
            items.push(row("Colors on the graphics card", Card, colour));
        }
        items.push(option(crate::antivirus::enabled(), on));
    }
}

fn option(scan: bool, on: bool) -> Row {
    if scan {
        row(SCANNING, Keep, false)
    } else {
        row("Decode on the graphics card", Decode, on)
    }
}

pub(super) fn prompt(id: u64, file: bool) -> Vec<Row> {
    choices(id, file, crate::antivirus::enabled())
}

fn choices(id: u64, file: bool, scan: bool) -> Vec<Row> {
    let cancel = row("Cancel    Esc", CancelDecoder(id), false);
    if scan {
        return vec![row(SCANNING, Keep, false), cancel];
    }
    let mut rows = vec![
        row("Enable hardware decoding?", Keep, false),
        row(
            "This turns off decoder isolation and its limits.",
            Keep,
            false,
        ),
        row(
            "You have less protection against malicious files.",
            Keep,
            false,
        ),
        row("Use only with trusted local files.", Keep, false),
        cancel,
    ];
    if file {
        rows.push(row("Enable for this file", Consent(id, false), false));
    }
    rows.push(row("Enable for this session", Consent(id, true), false));
    rows
}

#[test]
fn scanning_keeps_hardware_decoding_off() {
    for on in [false, true] {
        assert!(matches!(option(true, on), (_, Keep, false)));
        let (_, action, tick) = option(false, on);
        assert!(matches!(action, Decode));
        assert_eq!(tick, on);
        let choices = choices(5, on, true);
        assert!(matches!(choices[1].1, CancelDecoder(5)));
        assert!(choices.iter().all(|r| !matches!(r.1, Consent(..))));
    }
}

#[test]
fn cancel_precedes_both_grants_and_file_requires_eligibility() {
    for file in [false, true] {
        let rows = choices(71, file, false);
        assert!(rows.iter().any(|r| r.0.contains("decoder isolation")));
        assert!(rows.iter().any(|r| r.0.contains("malicious files")));
        assert!(rows.iter().any(|r| r.0.contains("trusted local files")));
        let choices = rows.iter().map(|r| r.1);
        let mut actions = choices.filter(|a| !matches!(a, Keep));
        assert!(matches!(actions.next(), Some(CancelDecoder(71))));
        if file {
            assert!(matches!(actions.next(), Some(Consent(71, false))));
        }
        assert!(matches!(actions.next(), Some(Consent(71, true))));
        assert!(actions.next().is_none());
    }
}

#[test]
fn users_can_end_a_session_with_no_graphics_controls() {
    let mut rows = Vec::new();
    append(&mut rows, false, false, false);
    assert!(rows.is_empty());
    append(&mut rows, false, false, true);
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| !matches!(r.1, Card)));
}
