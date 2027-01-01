//! The field, pointer list and Enter follow the same live command order.
use super::*;

fn row(name: &str, enabled: bool) -> Entry {
    Entry {
        name: name.into(),
        shortcut: String::new(),
        enabled,
        owner: Menu::Help,
        position: 0,
        action: Action::Menu(Menu::About),
    }
}

fn sample() -> Desktop {
    let mut ui = Desktop {
        menu: Some(Menu::Commands),
        ..Desktop::default()
    };
    let rows = vec![
        row("First", true),
        row("Été Alpha", false),
        row("Last Alpha", true),
    ];
    ui.commands.update(rows, 1);
    ui.commands.visible(0, 2);
    ui
}

#[test]
fn every_word_must_match_and_disabled_results_cannot_run() {
    let mut ui = sample();
    ui.insert("alpha ÉTÉ");
    assert_eq!(ui.commands.results.len(), 1);
    assert_eq!(ui.commands.cursor, None);
    ui.move_command(false);
    assert!(matches!(ui.commands.submit(), Action::Keep));
    ui.replace_field("  lAsT   alpha ");
    assert_eq!(ui.commands.results[0].name, "Last Alpha");
    assert!(matches!(ui.commands.submit(), Action::RunCommand(0)));
    ui.move_caret(K::A, true, false);
    ui.insert("missing");
    assert!(ui.commands.results.is_empty());
    assert!(matches!(ui.commands.submit(), Action::Keep));
}

#[test]
fn arrows_skip_disabled_rows_and_scroll_before_the_next_draw() {
    let mut ui = sample();
    ui.move_command(false);
    assert_eq!(ui.commands.cursor, Some(2));
    assert_eq!(ui.page, 1);
    ui.move_command(false);
    assert_eq!(ui.page, 0);
    assert_eq!(ui.commands.cursor, Some(0));
    ui.move_command(true);
    assert_eq!(ui.commands.cursor, Some(2));
    ui.focus_command(1);
    assert_eq!(ui.commands.cursor, Some(2));
    assert_eq!(ui.commands.visible(0, 2), 0);
    assert_eq!(ui.commands.cursor, Some(0));
}

#[test]
fn list_changes_cannot_swap_in_an_unrelated_command_for_enter() {
    let mut ui = sample();
    ui.move_command(false);
    let search = &mut ui.commands;
    search.update(vec![row("Last Alpha", true), row("Other", true)], 1);
    assert_eq!(search.cursor, Some(0));
    search.update(vec![row("Other", true)], 2);
    assert!(matches!(search.submit(), Action::Keep));
    ui.replace_field("oth");
    assert!(ui.commands.painted(Action::RunCommand(0)).is_none());
    ui.commands.visible(0, 1);
    assert!(ui.commands.painted(Action::RunCommand(0)).is_some());
}

#[test]
fn command_search_does_not_modify_queue_or_caption_queries() {
    let mut ui = sample();
    ui.lib.query = "queue".into();
    ui.sub.query = "captions".into();
    ui.replace_field("files");
    assert_eq!(ui.field_value(), "files");
    ui.menu = Some(Menu::Search);
    assert_eq!(ui.field_value(), "queue");
    ui.menu = Some(Menu::Find);
    assert_eq!(ui.field_value(), "captions");
}
