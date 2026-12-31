//! Validate panel sizing, build identification and modal visibility.
use super::*;

#[test]
fn page_keeps_the_last_rows_visible_after_the_menu_shrinks() {
    let ui = Desktop {
        page: 200,
        ..Desktop::default()
    };
    let items = vec![("row".to_string(), Action::Hide, false); 3];
    let row = controls::tall(&items[0], false);
    assert_eq!(page_range(&ui, &items, row * 2), (1, 2));
    assert_eq!(page_range(&ui, &items, 0), (2, 1));
    assert_eq!(page_range(&ui, &[], 0), (0, 1));
}

#[test]
fn compact_panel_stays_below_the_film_unless_fullscreen() {
    let mut ui = Desktop {
        layout: Layout::Compact,
        ..Desktop::default()
    };
    let layout = Frame::layout(&ui, (900, 600));
    assert!(layout.compact);
    assert_eq!(
        (layout.top, layout.bottom, layout.vh, layout.side),
        (56, 488, 144, 0)
    );
    ui.full = true;
    let layout = Frame::layout(&ui, (900, 600));
    assert!(!layout.show);
    assert_eq!(
        (layout.top, layout.bottom, layout.vh, layout.side),
        (0, 600, 600, 0)
    );
}

#[test]
fn hidden_playback_controls_do_not_hide_preferences_or_confirmation() {
    let mut ui = Desktop {
        full: true,
        hidden: true,
        ..Desktop::default()
    };
    assert!(hide_controls(&ui));
    let settings = Menu::Preferences(preferences::Page::Main);
    for menu in [settings, Menu::Playlist, Menu::Decoder(17)] {
        ui.menu = Some(menu);
        assert!(!hide_controls(&ui));
    }
    ui.history.look = Look::Contrast;
    assert_eq!(palette(&ui).ink, Color::WHITE);
}

#[test]
fn final_status_fact_uses_the_build_version() {
    assert_eq!(VERSION, format!("v{}", env!("CARGO_PKG_VERSION")));
}
