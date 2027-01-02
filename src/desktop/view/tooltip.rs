//! Delay and resolve hints from the current targets and current key bindings.
use super::*;
use look::tokens::{DELAY, TOOLTIP_MAX};

type Point = (i32, i32);

#[derive(Default)]
pub(in crate::desktop) struct Hover {
    since: Option<Instant>,
    place: Option<(Point, Option<Menu>)>,
    hidden: bool,
    pub(in crate::desktop) visible: bool,
}

impl Hover {
    pub(in crate::desktop) fn observe(&mut self, event: &sdl2::event::Event) {
        use sdl2::{event::Event, event::WindowEvent};
        let visible = match event {
            Event::MouseMotion { .. } => true,
            Event::MouseButtonDown { .. }
            | Event::MouseWheel { .. }
            | Event::KeyDown { .. }
            | Event::Window {
                win_event: WindowEvent::Leave | WindowEvent::FocusLost,
                ..
            } => false,
            _ => return,
        };
        self.hidden = !visible;
        self.since = None;
    }

    fn ready(&mut self, pos: Point, menu: Option<Menu>, now: Instant) -> bool {
        if self.hidden {
            return false;
        }
        if self.place.replace((pos, menu)) != Some((pos, menu)) {
            self.since = None;
        }
        let start = self.since.get_or_insert(now);
        now.saturating_duration_since(*start) >= DELAY
    }
}

fn name(a: Action, p: &Player) -> Option<&'static str> {
    Some(match a {
        Action::Manual(manual::Target::Close) => "Close Help (Ctrl+W)",
        Action::Manual(manual::Target::Clear) => "Clear search",
        Action::Key(K::P) => "Previous file",
        Action::Key(K::N) => "Next file",
        Action::Key(K::Space) => {
            if p.playing {
                "Pause"
            } else {
                "Play"
            }
        }
        _ => return sound_video(a, p),
    })
}

fn sound_video(a: Action, p: &Player) -> Option<&'static str> {
    Some(match a {
        Action::Key(K::M) => {
            if p.volume == 0. {
                "Unmute"
            } else {
                "Mute"
            }
        }
        Action::Key(K::C) => "Toggle captions",
        Action::Key(K::S) => "Stop",
        Action::Key(K::F) => {
            if p.ui.full {
                "Leave full screen"
            } else {
                "Full screen"
            }
        }
        Action::Key(K::X) => "Shuffle",
        Action::Menu(Menu::Repeat) => "Repeat",
        _ => return navigation(a),
    })
}

fn navigation(a: Action) -> Option<&'static str> {
    Some(match a {
        Action::Menu(Menu::Main) => "Show menus",
        Action::Menu(Menu::AddTo) => "Add to queue",
        Action::Menu(Menu::Search) => "Filter queue",
        Action::Menu(Menu::Library) => "Queue commands",
        Action::Menu(Menu::Tabs) => "Switch queues",
        _ => return tools(a),
    })
}

fn tools(a: Action) -> Option<&'static str> {
    Some(match a {
        Action::Details => "File details",
        Action::ToggleQueue => "Toggle queue",
        Action::Drop(_) => "Remove from queue",
        Action::CloseTab(_) => "Close queue",
        Action::Volume => "Volume · double-click to reset",
        Action::Interval => "Image duration · double-click for Manual",
        _ => return None,
    })
}

fn shortcut(title: &str, binding: Option<String>) -> String {
    match binding {
        Some(key) => format!("{title} ({key})"),
        None => title.to_owned(),
    }
}

fn describe(p: &Player, r: Rect, a: Action) -> Option<String> {
    if matches!(a, Action::Menu(Menu::Diagnostics)) && p.ui.menu.is_none() {
        return Some(status(p));
    }
    if r.size() == (32, 32) && p.ui.menu.is_some_and(modal) {
        return Some("Close (Esc)".into());
    }
    if let Action::Edit(edit) = a {
        return caption_hint(&p.ui.sub, edit);
    }
    if let Some(text) = extra(p, r, a) {
        return Some(text);
    }
    let binding = match a {
        Action::Menu(Menu::Repeat) => p.binding_for(Action::Key(K::R)),
        _ => p.binding_for(a),
    };
    Some(shortcut(name(a, p)?, binding))
}

fn caption_hint(sub: &captions::Captions, edit: captions::Edit) -> Option<String> {
    use captions::{Edit, Field::Font};
    let i = match edit {
        Edit::Pick(Font, i) => i,
        Edit::Toggle(Font) => sub.selected(Font),
        _ => return None,
    };
    Some(sub.font_label(i))
}

fn extra(p: &Player, r: Rect, a: Action) -> Option<String> {
    if let Action::Track(i) | Action::Recent(i) = a {
        return if matches!(a, Action::Recent(_)) {
            p.ui.history.recent.get(i).map(|v| filename(&v.0))
        } else {
            p.list.get(i).map(|v| filename(v))
        };
    }
    let disabled = matches!(a, Action::Keep) && r.height() == 28;
    if disabled && p.ui.menu == Some(Menu::Defaults) {
        let hint = if p.ui.defaults.busy() {
            "Wait for the default applications to finish updating"
        } else {
            "Select at least one file type first"
        };
        return Some(hint.into());
    }
    None
}

fn text(p: &Player) -> Option<String> {
    let point = p.ui.mouse;
    if let Some(&(r, a)) =
        p.ui.buttons
            .iter()
            .rev()
            .find(|(r, _)| r.contains_point(point))
    {
        return describe(p, r, a);
    }
    if point.1 < 27 && p.ui.menu.is_none() {
        return p.list.get(p.idx).map(|v| filename(v));
    }
    None
}

fn placement((x, y): Point, (w, h): Point, (width, height): Point) -> Rect {
    let left = (x + 12).clamp(0, (w - width).max(0));
    let below = y + 18;
    let top = if below + height > h {
        (y - height - 8).max(0)
    } else {
        below
    };
    rect(left, top, width.min(w), height.min(h))
}

pub(super) fn draw(c: &mut WindowCanvas, f: &Font, p: &mut Player, t: Theme) {
    let theme = t;
    let mouse = p.ui.mouse;
    p.ui.tooltip.visible = false;
    let ready = p.ui.tooltip.ready(mouse, p.ui.menu, Instant::now());
    if !ready || p.ui.capture.tile.is_some() {
        return;
    }
    let Some(text) = text(p) else {
        return;
    };
    let Ok(size) = zoom::size(c) else {
        return;
    };
    p.ui.tooltip.visible = true;
    let limit = size.0.min(TOOLTIP_MAX);
    let lines = wrap(f, &text, TEXT, limit - 8);
    let width = lines.iter().map(|s| measure(f, s, TEXT)).max().unwrap_or(0);
    let height = 8 + 16 * lines.len() as i32;
    let r = placement(mouse, size, ((width + 8).min(limit), height));
    fill(c, r, theme.panel);
    look::frame(c, r, theme.edge);
    for (i, line) in lines.iter().enumerate() {
        let y = r.y() + 16 * (i as i32 + 1);
        if y + 3 >= r.bottom() {
            break;
        }
        label(c, line, ((r.x() + 4, y), width + 1), (f, TEXT, theme.ink));
    }
}

#[test]
fn hints_wait_half_a_second_and_restart_after_motion_or_menu_change() {
    let t = Instant::now();
    let mut h = Hover::default();
    assert!(!h.ready((4, 5), None, t));
    assert!(!h.ready((4, 5), None, t + Duration::from_millis(499)));
    assert!(h.ready((4, 5), None, t + Duration::from_millis(500)));
    assert!(!h.ready((4, 6), None, t + Duration::from_secs(1)));
    assert!(!h.ready((4, 6), Some(Menu::View), t + Duration::from_secs(2)));
    assert_eq!(shortcut("Play", Some("F12".into())), "Play (F12)");
}

#[test]
fn hints_fit_every_screen_edge() {
    for pos in [(0, 0), (859, 0), (0, 479), (859, 479)] {
        let at = placement(pos, (860, 480), (400, 74));
        assert!(rect(0, 0, 860, 480).contains_rect(at));
    }
}
