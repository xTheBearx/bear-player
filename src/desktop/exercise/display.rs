//! Check layouts, fullscreen controls, menu hit targets and overlays.
use super::input::press;
use crate::{
    LOUDEST, Player,
    desktop::{
        Action, Layout, Menu, associations, cascade, decoder, dials, keys, look::Look, sound, view,
        zoom,
    },
};
use bear_player::font::Font;
use sdl2::{keyboard::Keycode as K, pixels::PixelFormatEnum, rect::Rect, render::WindowCanvas};

pub(super) fn exercise(
    p: &mut Player,
    c: &mut WindowCanvas,
    font: &Font,
    surface: &mut view::Surface,
) {
    c.window_mut().set_size(860, 480).unwrap();

    let mut screen = Screen { font, surface };
    screen.layouts(p, c);
    screen.layout_shortcut(p, c);
    screen.fullscreen(p, c);
    screen.file_types(p, c);
    screen.volume(p, c);
    resizing(p, c, font);
    overlays(p, c, font);
}

struct Screen<'a, 'texture> {
    font: &'a Font,
    surface: &'a mut view::Surface<'texture>,
}

fn tracks(p: &Player) -> bool {
    p.ui.buttons.iter().any(|b| matches!(b.1, Action::Track(_)))
}

fn can_copy(p: &Player) -> bool {
    p.ui.buttons.iter().any(|b| matches!(b.1, Action::Copy))
}

fn retains_pixels(c: &WindowCanvas) -> bool {
    !c.info().name.starts_with("direct3d")
}

impl Screen<'_, '_> {
    fn present(&mut self, p: &mut Player, c: &mut WindowCanvas) {
        view::present(self.surface, c, self.font, p).unwrap();
    }

    fn layouts(&mut self, p: &mut Player, c: &mut WindowCanvas) {
        for look in Look::ALL {
            self.present(p, c);
            press(p, c, &|a| matches!(a, Action::Menu(Menu::View)));
            self.present(p, c);
            press(p, c, &|a| matches!(a, Action::SelectLook(v) if *v == look));
            assert_eq!(p.ui.history.look, look);
            assert!(p.ui.menu.is_none());
            let t = look.theme(None);
            for v in [Layout::Cinema, Layout::Compact, Layout::Split] {
                self.present(p, c);
                press(p, c, &|a| matches!(a, Action::View(l) if *l == v));
                self.present(p, c);
                assert!(tracks(p) == (v != Layout::Cinema));
                press(p, c, &|a| matches!(a, Action::Details));
                self.present(p, c);
                assert!(p.ui.facts && !tracks(p));
                assert!(can_copy(p));
                press(p, c, &|a| matches!(a, Action::Details));
                // Direct3D gives the picture away once it is shown.
                if v == Layout::Split && retains_pixels(c) {
                    let pixel = self.panel_pixel(p, c);
                    assert_eq!(pixel, [t.panel.r, t.panel.g, t.panel.b]);
                }
                assert!(!p.playing);
                assert_eq!(p.pos, 6.);
            }
        }
    }

    fn layout_shortcut(&mut self, p: &mut Player, c: &mut WindowCanvas) {
        use Action::View;
        use Layout::{Cinema, Compact, Split};
        use sdl2::keyboard::Mod;

        self.present(p, c);
        let saved = p.ui.active_index();
        let split = p.ui.buttons.iter().position(|b| matches!(b.1, View(Split)));
        p.ui.set_cursor(Some(split.unwrap()));
        let shortcut = p.key_binding(K::Num2, Mod::LCTRLMOD).unwrap();
        p.action(shortcut, c).unwrap();
        // Key events can arrive before the next draw.
        for key in [K::Return, K::Space] {
            assert!(matches!(p.focus_key(key, false), Some(View(Cinema))));
        }
        let next = p.focus_key(K::Right, false).unwrap();
        assert!(matches!(next, View(Compact)));
        p.action(next, c).unwrap();
        self.present(p, c);
        assert!(matches!(p.ui.focused_control(), Some((_, View(Compact)))));
        assert!(matches!(p.focus_key(K::Tab, false), Some(Action::Keep)));
        p.action(View(Split), c).unwrap();
        assert!(matches!(p.ui.focused_control(), Some((_, Action::Details))));
        p.ui.set_cursor(saved);
    }

    fn panel_pixel(&mut self, p: &mut Player, c: &mut WindowCanvas) -> Vec<u8> {
        self.present(p, c);
        c.read_pixels(Rect::new(845, 300, 1, 1), PixelFormatEnum::RGB24)
            .unwrap()
    }

    fn fullscreen(&mut self, p: &mut Player, c: &mut WindowCanvas) {
        // Full screen: the controls float, dark in either look.
        p.ui.history.look = Look::Light;
        p.ui.full = true;
        self.present(p, c);
        assert!(
            p.ui.buttons
                .iter()
                .all(|b| !matches!(b.1, Action::View(_) | Action::Track(_)))
        );
        press(p, c, &|a| matches!(a, Action::Details));
        self.present(p, c);
        decoder::exercise(p, c, self.font, self.surface);
        p.action(Action::Hide, c).unwrap();
        assert_eq!(p.facts().unwrap().get("Video", "Decoded by"), None);
        assert!(can_copy(p));

        self.fullscreen_menus(p, c);
        let (left, width, _) = p.ui.track;
        assert!(left > 40);
        p.scrub(left + width / 2);
        assert!((p.pos - 10.).abs() < 0.1);
        p.seek(6.);
        p.ui.full = false;
        p.ui.history.look = Look::Dark;
        self.present(p, c);
    }

    fn fullscreen_menus(&mut self, p: &mut Player, c: &mut WindowCanvas) {
        press(p, c, &|a| matches!(a, Action::ToggleQueue));
        self.present(p, c);
        assert!(p.ui.buttons.iter().any(|b| matches!(b.1, Action::Track(_))));
        press(p, c, &|a| matches!(a, Action::ToggleQueue));
        press(p, c, &|a| matches!(a, Action::Menu(Menu::Main)));
        self.present(p, c);
        press(p, c, &|a| matches!(a, Action::Menu(Menu::Audio)));
        self.present(p, c);
        press(p, c, &|a| matches!(a, Action::Menu(Menu::Main)));
        p.action(Action::Hide, c).unwrap();
    }

    fn file_types(&mut self, p: &mut Player, c: &mut WindowCanvas) {
        let facts = p.loader.details().unwrap();
        assert_eq!(facts.get("File", "Name"), Some("a.y4m"));
        assert_eq!(facts.get("Video", "Picture size"), Some("2 × 1"));
        p.action(Action::Menu(Menu::Defaults), c).unwrap();
        for group in 0..associations::GROUPS.len() {
            p.action(Action::Group(group), c).unwrap();
            self.present(p, c);

            check_group(p, group);
            let button =
                p.ui.buttons
                    .iter()
                    .find(|v| matches!(v.1, Action::FileType(_)))
                    .unwrap();
            let point = button.0.center();
            let first = p.hit(point.x, point.y).unwrap();
            assert!(matches!(first, Action::FileType(_)));
            p.action(first, c).unwrap();
            assert_eq!(p.ui.defaults.selected.len(), group + 1);
        }
        p.action(Action::Hide, c).unwrap();
        p.action(Action::Menu(Menu::Defaults), c).unwrap();
        assert!(p.ui.defaults.selected.is_empty());
        assert!(!p.ui.defaults.busy());
        p.action(Action::Hide, c).unwrap();
    }
}

fn check_group(p: &Player, group: usize) {
    let mut visible = 0;
    for (r, a) in &p.ui.buttons {
        if let Action::FileType(i) = a {
            assert_eq!(associations::TYPES[*i].group, group);
            let hit = p.hit(r.center().x, r.center().y);
            assert!(matches!(hit, Some(Action::FileType(j)) if j == *i));
            visible += 1;
        }
    }
    assert_eq!(
        visible,
        associations::TYPES
            .iter()
            .filter(|t| t.group == group)
            .count()
    );
}

impl Screen<'_, '_> {
    fn volume(&mut self, p: &mut Player, c: &mut WindowCanvas) {
        c.window_mut().set_size(1100, 680).unwrap();
        self.present(p, c);
        let before = p.volume;
        let area =
            p.ui.buttons
                .iter()
                .find(|b| matches!(b.1, Action::Volume))
                .unwrap()
                .0;
        assert!(matches!(
            p.hit(area.center().x, area.center().y),
            Some(Action::Volume)
        ));
        p.ui.dial = Some((area.x(), area.width() as i32));
        p.slide(area.right() + 50);
        assert_eq!(p.volume, LOUDEST);
        p.slide(area.x() + area.width() as i32 * 2 / 3 + 1);
        assert_eq!(p.volume, 1.);

        volume_keys(p, c);
        p.slide(area.left() - 50);
        assert_eq!(p.volume, 0.);
        p.volume = before;
        p.ui.dial = None;
        c.window_mut().set_size(1000, 580).unwrap();
    }
}

fn volume_keys(p: &mut Player, c: &mut WindowCanvas) {
    // The keys go on from there in steps, up to the same end.
    let steps = [(K::Up, 3, 1.15), (K::Up, 30, LOUDEST), (K::Down, 10, 1.)];
    for (key, count, end) in steps {
        for _ in 0..count {
            p.action(Action::Key(key), c).unwrap()
        }
        assert_eq!(p.volume, end)
    }
}

const MENUS: [Menu; 25] = [
    Menu::Disc,
    Menu::Servers,
    Menu::Files,
    Menu::Updates,
    Menu::Recent,
    Menu::Library,
    Menu::Search,
    Menu::Saved,
    Menu::Tabs,
    Menu::AddTo,
    Menu::Marks,
    Menu::Audio,
    Menu::Sound,
    Menu::Devices,
    Menu::Subtitles,
    Menu::Style,
    Menu::Find,
    Menu::Align,
    Menu::Secondary,
    Menu::Video,
    Menu::Chapters,
    Menu::Color,
    Menu::View,
    Menu::Size,
    Menu::Play,
];

fn resizing(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    for m in MENUS {
        p.action(Action::Menu(m), c).unwrap();
        view::draw(c, font, p).unwrap();
        // Everything keeps its place when the interface is larger. Letters
        // may be a little narrower.
        let small: Vec<_> = p.ui.buttons.iter().map(|b| b.0).collect();
        c.window_mut().set_size(1500, 870).unwrap();
        zoom::with(1.5, || view::draw(c, font, p)).unwrap();
        assert_eq!(small.len(), p.ui.buttons.len());
        for (a, (b, _)) in small.into_iter().zip(&p.ui.buttons) {
            let far = |a: i32, b: i32| (a - b).abs() > 12;
            assert!(
                !far(a.x(), b.x()) && !far(a.right(), b.right()),
                "{a:?} {b:?}"
            );
            assert_eq!((a.y(), a.height()), (b.y(), b.height()));
        }
        c.window_mut().set_size(1000, 580).unwrap();
    }
}

fn overlays(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    let has_marker = |p: &Player, key| {
        p.ui.buttons
            .iter()
            .any(|(_, a)| matches!(a, Action::Key(k) if *k == key))
    };
    for live in [false, true] {
        p.media.as_mut().unwrap().source.live = live;
        view::draw(c, font, p).unwrap();
        for k in [K::LeftBracket, K::RightBracket] {
            assert_eq!(has_marker(p, k), !live);
        }
    }
    p.media.as_mut().unwrap().source.live = false;
    check_outputs(p, c, font);
    dials::exercise(p, c, font);
    sound::exercise(p, c, font);
    cascade::exercise(p, c, font);
    keys::exercise(p, c, font);
    disc_overlays(p, c, font);
}

fn check_outputs(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    p.action(Action::Menu(Menu::Audio), c).unwrap();
    let devices = Action::Beside(dials::Side::List(Menu::Devices));
    p.action(devices, c).unwrap();
    // A redraw must only use the saved list, even if actual devices differ.
    p.ui.output_devices = vec!["Front".into(), "Rear".into()];
    p.let_go();
    view::draw(c, font, p).unwrap();
    let buttons: Vec<_> =
        p.ui.buttons
            .iter()
            .filter_map(|(_, action)| {
                if let Action::Device(i) = action {
                    Some(*i)
                } else {
                    None
                }
            })
            .collect();
    assert_eq!(buttons, [None, Some(0), Some(1)]);
    p.action(Action::Hide, c).unwrap();
}

fn disc_overlays(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    p.action(Action::Menu(Menu::Disc), c).unwrap();
    p.ui.disc_picture = Some(bear_player::dvd::MenuPicture::still(
        160,
        120,
        vec![80; 160 * 120 * 3],
        vec![(2, [40, 30, 120, 90])],
    ));
    view::draw(c, font, p).unwrap();
    assert!(matches!(p.hit(330, 317), Some(Action::DiscButton(2))));
    assert!(matches!(p.hit(30, 90), Some(Action::Hide)));
    p.ui.menu = None;
    p.ui.disc_picture = None;
    let size = c.window().size();
    p.action(Action::Key(K::Y), c).unwrap();
    assert!(p.ui.pip.is_some());
    p.action(Action::Key(K::Y), c).unwrap();
    assert_eq!(c.window().size(), size);
    p.ui.hidden = true;
    view::draw(c, font, p).unwrap();
    assert!(p.ui.buttons.is_empty());
    p.ui.hidden = false;
}
