//! Check text input ownership and click confirmation.
use super::*;

#[test]
fn only_text_editors_request_sdl_input() {
    for menu in [
        Menu::Network,
        Menu::Find,
        Menu::Align,
        Menu::Name,
        Menu::Search,
        Menu::Bookmark,
    ] {
        assert!(typing(Some(menu)));
    }
    for menu in [
        None,
        Some(Menu::Files),
        Some(Menu::Playlist),
        Some(Menu::Sound),
    ] {
        assert!(!typing(menu));
    }
}

#[test]
fn decoder_double_click_cannot_confirm() {
    let consent = Action::Consent(17, true);
    assert!(decoder_click(17, Some(consent), 2).is_none());
    assert!(decoder_click(17, Some(consent), 3).is_none());
    assert!(matches!(
        decoder_click(17, None, 1),
        Some(Action::CancelDecoder(17))
    ));
    assert!(matches!(
        decoder_click(17, Some(consent), 1),
        Some(Action::Consent(17, true))
    ));
}
