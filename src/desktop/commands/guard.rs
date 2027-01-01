// Ignore old hits after a keyboard shortcut or drop has changed menus.
#[cfg(test)]
use crate::desktop::view;
use crate::desktop::{Action, Menu};

pub(super) fn stale(action: Action, menu: Option<Menu>) -> bool {
    use Action::{CancelDecoder, Consent};
    use Menu::Decoder;
    match action {
        Action::Edit(_) => menu != Some(Menu::Style),
        Action::FinishSound(_) | Action::Sound(_) => menu != Some(Menu::Sound),
        Action::Preference(_) => !matches!(menu, Some(Menu::Preferences(_))),
        Action::Scan => menu != Some(Menu::Files),
        Action::Decode => menu != Some(Menu::Video),
        Consent(id, _) | CancelDecoder(id) => menu != Some(Decoder(id)),
        Action::Repair(choice) => !choice.shown(menu),
        _ => stale_help(action, menu),
    }
}

fn stale_help(action: Action, menu: Option<Menu>) -> bool {
    use Action::CheckUpdate;
    use Action::{DownloadUpdate, InstallUpdate, OpenDiagnostics, ReleasePage};
    use Menu::{Help, Updates};
    match action {
        Action::ReleaseNotes | Action::SigningDetails | Action::CopyFingerprint => {
            !matches!(menu, Some(Menu::About | Updates))
        }
        InstallUpdate | DownloadUpdate | ReleasePage => menu != Some(Updates),
        OpenDiagnostics | CheckUpdate => !matches!(
            (action, menu),
            (_, Some(Help)) | (CheckUpdate, Some(Updates))
        ),
        _ => false,
    }
}

#[test]
fn only_help_and_check_again_can_start_update_checks() {
    use Menu::{About, Files, Guide, Help, Updates};
    for menu in [Help, Updates] {
        assert_eq!(view::home(menu), Help);
        assert!(!stale(Action::CheckUpdate, Some(menu)));
    }
    for menu in [None, Some(Files), Some(About), Some(Guide)] {
        assert!(stale(Action::CheckUpdate, menu));
    }
}

#[test]
fn decoder_approval_requires_the_current_prompt() {
    let video = Some(Menu::Video);
    let current = Some(Menu::Decoder(42));
    assert_eq!(view::home(Menu::Decoder(42)), Menu::Video);
    assert!(!stale(Action::Decode, video));
    assert!(stale(Action::Decode, current));
    assert!(stale(Action::Decode, None));
    let actions = [
        Action::Consent(42, false),
        Action::Consent(42, true),
        Action::CancelDecoder(42),
    ];
    for action in actions {
        assert!(!stale(action, current));
        for menu in [None, video, Some(Menu::Decoder(41))] {
            assert!(stale(action, menu));
        }
    }
}

#[test]
fn publisher_actions_require_the_current_dialog() {
    for action in [
        Action::SigningDetails,
        Action::CopyFingerprint,
        Action::ReleaseNotes,
    ] {
        assert!(!stale(action, Some(Menu::About)));
        assert!(!stale(action, Some(Menu::Updates)));
        for menu in [None, Some(Menu::Help), Some(Menu::Guide)] {
            assert!(stale(action, menu));
        }
    }
}
