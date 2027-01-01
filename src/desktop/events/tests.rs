//! Check text input ownership and click confirmation.
use super::*;
mod command_search;

#[test]
fn only_text_editors_request_sdl_input() {
    for menu in [
        Menu::Commands,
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

/// Share the SDL driver's single thread with the transport exercise.
pub(in crate::desktop) fn dialog_actions(
    p: &mut Player,
    c: &mut sdl2::render::WindowCanvas,
    font: &Font,
) {
    access::exercise(p, c, font);
    command_search::exercise(p, c, font);
    let ctx = c.window().subsystem().sdl();
    field_clicks(p, c, font);
    focus_controls(p, c, font);
    let count = p.list.len();
    assert!(count > 0);
    for menu in [Menu::Defaults, Menu::About, Menu::Network, Menu::Playlist] {
        p.action(Action::Menu(menu), c).unwrap();
        view::draw(c, font, p).unwrap();
        for (k, held) in [
            (K::Delete, Mod::NOMOD),
            (K::O, Mod::LCTRLMOD),
            (K::Q, Mod::LCTRLMOD),
            (K::Space, Mod::NOMOD),
        ] {
            let result = key(p, c, (k, held), &ctx).unwrap();
            assert!(matches!(result, Input::Consumed), "{menu:?} {k}");
        }
        assert_eq!(p.list.len(), count);
        assert_eq!(p.ui.menu, Some(menu));
        p.action(Action::Hide, c).unwrap();
    }
}

#[test]
fn dialog_boundary_blocks_stale_clicks_and_drops() {
    use sdl2::mouse::MouseButton;
    let click = Event::MouseButtonDown {
        timestamp: 0,
        window_id: 1,
        which: 0,
        mouse_btn: MouseButton::Left,
        clicks: 1,
        x: 0,
        y: 0,
    };
    let drop = Event::DropFile {
        timestamp: 0,
        window_id: 1,
        filename: "example.mkv".into(),
    };
    check_modal_inputs(click, drop);
}

fn check_modal_inputs(click: Event, drop: Event) {
    let mut ui = Desktop::default();
    for menu in [
        Menu::Decoder(1),
        Menu::Defaults,
        Menu::Network,
        Menu::Sound,
        Menu::About,
        Menu::Style,
        Menu::Playlist,
        Menu::Updates,
        Menu::Find,
        Menu::Bookmark,
        Menu::Name,
        Menu::Align,
        Menu::Preferences(preferences::Page::Main),
    ] {
        ui.menu = Some(menu);
        assert!(blocks_background(&ui, &click));
        assert!(blocks_background(&ui, &drop));
        ui.input_owner = ui.menu;
        assert!(!blocks_background(&ui, &click));
        ui.menu = None;
        assert!(blocks_background(&ui, &click));
        ui.input_owner = None;
        assert!(!blocks_background(&ui, &drop));
    }
}

fn field_clicks(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    for menu in [
        Menu::Network,
        Menu::Name,
        Menu::Bookmark,
        Menu::Search,
        Menu::Find,
        Menu::Align,
    ] {
        p.action(Action::Menu(menu), c).unwrap();
        p.ui.insert("https://example.invalid/demo");
        view::draw(c, font, p).unwrap();
        let field = p.ui.buttons.iter().find(|b| matches!(b.1, Action::Field));
        let pos = field.expect("a text target").0.center();
        assert!(press(p, pos.x, pos.y, 1).is_none());
        assert_eq!(p.ui.menu, Some(menu));
        p.let_go();
        check_submit(p, menu);
        p.ui.move_caret(K::A, true, false);
        p.ui.move_caret(K::Delete, false, false);
        p.action(Action::Hide, c).unwrap();
    }
}

fn check_submit(p: &Player, menu: Menu) {
    use Action::{Connect, Store};
    let buttons = p.ui.buttons.iter();
    let regular = buttons.filter(|b| matches!(b.1, Connect(false) | Store(_)));
    match menu {
        Menu::Network => {
            assert_eq!(regular.count(), 1);
            assert!(matches!(
                submit(p, false),
                Input::Action(Action::Connect(false))
            ));
            assert!(matches!(
                submit(p, true),
                Input::Action(Action::Connect(true))
            ));
        }
        Menu::Name | Menu::Bookmark => assert_eq!(regular.count(), 1),
        _ => assert_eq!(regular.count(), 0),
    }
}

#[test]
fn escape_only_closes_an_empty_filter() {
    let mut ui = Desktop::default();
    for menu in [Menu::Find, Menu::Align, Menu::Search] {
        ui.menu = Some(menu);
        ui.insert("Été bleu");
        assert!(matches!(close_field(&mut ui), Input::Consumed));
        assert!(ui.field_value().is_empty());
        assert_eq!(ui.menu, Some(menu));
        assert!(matches!(close_field(&mut ui), Input::Action(Action::Hide)));
    }
}

fn focus_controls(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    let ctx = c.window().subsystem().sdl();
    let menu = Menu::Sound;
    p.action(Action::Menu(menu), c).unwrap();
    view::draw(c, font, p).unwrap();
    let mut found = [false; 7];
    for _ in 0..24 {
        let _ = key(p, c, (K::Tab, Mod::NOMOD), &ctx).unwrap();
        let Some((_, a)) = p.ui.focused_control() else {
            panic!("Tab must focus a visible control");
        };
        use dsp::Control::*;
        let i = match a {
            Action::Sound(Bands(_)) => 0,
            Action::Sound(Dynamics(_)) => 1,
            Action::Sound(Level | Replay | Spectrum) => 2,
            Action::Sound(Reset) => 3,
            Action::Line => 4,
            Action::FinishSound(_) => 5,
            Action::Key(K::Space) => 6,
            _ => continue,
        };
        found[i] = true;
    }
    assert!(found.iter().all(|v| *v), "{found:?}");
    p.action(Action::Hide, c).unwrap();
}

impl Player {
    /// Send a left click through the event dispatcher after a real draw.
    pub(in crate::desktop) fn click_test_control(&mut self, c: &mut WindowCanvas, area: Rect) {
        let ctx = c.window().subsystem().sdl();
        let now = Instant::now();
        let mut timing = Timing {
            last: now,
            activity: now,
            checkpoint: now,
        };
        let events = left_click(c.window().id(), area);
        for e in events {
            if self.ui.input_owner != self.ui.menu {
                // Dismissing a modal blocks stale releases until the next draw.
                look::pointer(&e);
            }
            let outcome = timing.handle(self, c, e, (&ctx, false)).unwrap();
            assert!(matches!(outcome, Outcome::Handled));
        }
    }
}

fn left_click(window_id: u32, area: Rect) -> [Event; 2] {
    let point = area.center();
    macro_rules! left_button {
        ($phase:ident, $time:expr) => {
            Event::$phase {
                timestamp: $time,
                window_id,
                which: 0,
                mouse_btn: MouseButton::Left,
                clicks: 1,
                x: point.x,
                y: point.y,
            }
        };
    }
    [
        left_button!(MouseButtonDown, 0),
        left_button!(MouseButtonUp, 1),
    ]
}
