//! Resolve keyboard commands against the current input owner.
use super::*;

pub(super) fn text_input(p: &mut Player, text: &str, active: bool) {
    if p.ui.menu == Some(Menu::Style) {
        p.ui.sub.style_text(text);
        return;
    }
    if matches!(p.ui.menu, Some(Menu::Preferences(_))) {
        p.preference_text(text);
        return;
    }
    let focus = p.ui.focused_control();
    let field = matches!(focus, None | Some((_, Action::Field)));
    let active = active || p.ui.menu == Some(Menu::Commands);
    if active && typing(p.ui.menu) && field {
        p.ui.insert(text);
    }
}

fn prompt_key(p: &Player, k: K) -> Option<Input> {
    let action = match p.ui.menu? {
        Menu::Decoder(id) => match k {
            K::Escape | K::Return | K::KpEnter => Action::CancelDecoder(id),
            _ => return Some(Input::Consumed),
        },
        Menu::Unsaved if k == K::Escape => Action::Hide,
        Menu::Playlist if k == K::Escape => Action::Hide,
        Menu::Playlist if k == K::Return => {
            let pending = p.ui.pending_playlist.as_ref();
            if pending.is_some_and(playlist::Pending::has_local) {
                Action::Playlist(playlist::Choice::Local)
            } else {
                Action::Hide
            }
        }
        _ => return None,
    };
    Some(Input::Action(action))
}

fn preview_key(p: &mut Player, k: K, shift: bool) -> Option<Input> {
    let action = match p.ui.menu? {
        Menu::Style => p.ui.sub.style_key(k, shift).map(Action::Edit),
        Menu::Sound => match k {
            K::Return | K::KpEnter => Some(Action::FinishSound(true)),
            K::Escape => Some(Action::FinishSound(false)),
            K::Space => Some(Action::Key(k)),
            _ => {
                p.dial_key(k, shift);
                None
            }
        },
        _ => return None,
    };
    Some(action.map_or(Input::Consumed, Input::Action))
}

pub(super) fn key(
    p: &mut Player,
    c: &WindowCanvas,
    (k, keymod): (K, Mod),
    ctx: &sdl2::Sdl,
) -> Result<Input, String> {
    let ctrl = keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
    if p.gallery_key(k) || p.preference_key(k, keymod) {
        return Ok(Input::Consumed);
    }
    let shift = keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
    let menu = p.ui.menu;
    let alt = keymod.intersects(Mod::LALTMOD | Mod::RALTMOD);
    let chord = ctrl || alt;
    if let Some(action) = local_key(p, k, chord, shift) {
        return Ok(action);
    }
    match menu {
        Some(m) if typing(Some(m)) => field_key(p, k, keymod, ctx),
        Some(m) if view::modal(m) => Ok(match k {
            K::Escape => Input::Action(Action::Hide),
            _ => Input::Consumed,
        }),
        _ if !chord && p.dial_key(k, shift) => Ok(Input::Consumed),
        _ => Ok(shortcut(p, c, k, keymod)),
    }
}

fn local_key(p: &mut Player, k: K, chord: bool, shift: bool) -> Option<Input> {
    if !chord && let Some(action) = p.queue_key(k, shift) {
        return Some(Input::Action(action));
    }
    if !chord && let Some(action) = p.focus_key(k, shift) {
        return Some(Input::Action(action));
    }
    if let Some(input) = preview_key(p, k, shift).or_else(|| prompt_key(p, k)) {
        return Some(input);
    }
    if !chord && let Some(a) = p.menu_key(k) {
        return Some(Input::Action(a));
    }
    None
}

fn select_match(p: &Player) -> Input {
    let jump = |a: &Action| matches!(a, Action::Jump(_) | Action::Sync(_));
    let mut buttons = p.ui.buttons.iter();
    let action = buttons.find_map(|(_, a)| jump(a).then_some(*a));
    action.map_or(Input::Consumed, Input::Action)
}

fn shortcut(p: &mut Player, c: &WindowCanvas, k: K, keymod: Mod) -> Input {
    if k == K::Escape {
        return escape(p, c);
    }
    p.key_binding(k, keymod)
        .map_or(Input::Consumed, Input::Action)
}

fn escape(p: &mut Player, c: &WindowCanvas) -> Input {
    let action = if p.ui.pip.is_some() {
        Action::Key(K::Y)
    } else if p.ui.menu.is_some() {
        Action::Hide
    } else if c.window().fullscreen_state() != FullscreenType::Off {
        Action::Key(K::F)
    } else {
        return Input::Consumed;
    };
    Input::Action(action)
}

type Handled = Result<Input, String>;
fn field_key(p: &mut Player, k: K, mods: Mod, ctx: &sdl2::Sdl) -> Handled {
    let ctrl = mods.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD)
        && !mods.intersects(Mod::LALTMOD | Mod::RALTMOD);
    let shift = mods.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
    match k {
        K::Up | K::Down if p.ui.menu == Some(Menu::Commands) => {
            p.ui.move_command(k == K::Up);
        }
        K::Return | K::KpEnter => return Ok(submit(p, ctrl)),
        K::Escape => return Ok(close_field(&mut p.ui)),
        K::C | K::X if ctrl => p.ui.copy_field(ctx, k == K::X)?,
        K::V if ctrl => {
            if let Some(text) = paste(ctx)? {
                p.ui.insert(&text);
            }
        }
        _ => p.ui.move_caret(k, ctrl, shift),
    }
    Ok(Input::Consumed)
}

pub(super) fn submit(p: &Player, ctrl: bool) -> Input {
    let action = match p.ui.menu {
        Some(Menu::Network) => Action::Connect(ctrl),
        Some(Menu::Search) => Action::Hide,
        Some(Menu::Commands) => p.ui.commands.submit(),
        Some(Menu::Name) => Action::Store(false),
        Some(Menu::Bookmark) => Action::Store(true),
        _ => return select_match(p),
    };
    Input::Action(action)
}

pub(super) fn close_field(ui: &mut Desktop) -> Input {
    let query = match ui.menu {
        Some(Menu::Search) => Some(&mut ui.lib.query),
        Some(Menu::Find | Menu::Align) => Some(&mut ui.sub.query),
        _ => None,
    };
    if let Some(s) = query.filter(|s| !s.is_empty()) {
        s.clear();
        ui.editor = Default::default();
        ui.offset = 0;
        ui.page = 0;
        return Input::Consumed;
    }
    if ui.menu == Some(Menu::Network) {
        ui.url.clear()
    }
    Input::Action(Action::Hide)
}

#[cfg(test)]
impl Player {
    pub(in crate::desktop) fn check_caption_tab_order(&mut self, c: &mut WindowCanvas) {
        let ctx = c.window().subsystem().sdl();
        let cancel = captions::Field::ALL.len() + 2;
        let font = captions::Field::Font as usize;
        for shift in [Mod::LSHIFTMOD, Mod::RSHIFTMOD] {
            for (held, expected) in [(shift, cancel), (Mod::NOMOD, font)] {
                let tab = key(self, c, (K::Tab, held), &ctx).unwrap();
                let Input::Action(a) = tab else {
                    panic!("Caption dialog ignored Tab");
                };
                self.action(a, c).unwrap();
                assert_eq!(self.ui.sub.editor.focus, Some(expected));
            }
        }
    }
}
