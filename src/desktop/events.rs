//! Drive playback, window events and frame pacing on the SDL thread.

use super::*;

use sdl2::keyboard::Mod;

mod lifecycle;
use lifecycle::{finish_cycle, mode, startup};

fn paste(ctx: &sdl2::Sdl) -> Result<Option<String>, String> {
    let text = ctx.video()?.clipboard().clipboard_text().ok();
    let text = text.filter(|v| v.len() <= 8192);
    Ok(text.map(|v| v.trim().to_owned()))
}

fn poll(p: &mut Player, c: &mut WindowCanvas) -> bool {
    p.ui.fit.update(c, p.ui.history.size, p.ui.pip.is_some());
    let (w, h) = zoom::size(c).unwrap_or((1100, 680));
    p.session_tick();
    p.gallery_tick();
    p.segment_tick();
    p.analysis_tick();
    p.tile_tick();
    p.warm_images();
    p.poll_sidecars();
    p.refresh_folder();
    p.ui.servers.poll();
    if let Some(started) = p.ui.updates.poll() {
        if started {
            p.remember();
            return false;
        }
        p.msg = p.ui.updates.message.clone();
    }
    if let Some(message) = p.ui.defaults.poll() {
        p.msg = message;
    }
    p.update_capture(w, h);
    p.update_mend();
    p.answer();

    true
}

pub(super) fn typing(menu: Option<Menu>) -> bool {
    matches!(
        menu,
        Some(Menu::Network | Menu::Find | Menu::Align | Menu::Name | Menu::Search | Menu::Bookmark)
    )
}

struct Timing {
    last: Instant,
    activity: Instant,
    checkpoint: Instant,
}

impl Timing {
    fn advance(&mut self, p: &mut Player, ctx: &sdl2::Sdl) {
        p.watch_volume(false);
        let now = Instant::now();
        p.ui.hidden = p.ui.pip.is_some()
            || p.ui.full
                && p.playing
                && p.ui.over.is_none()
                && self.activity.elapsed() > Duration::from_secs(3)
                && p.ui.menu.is_none()
                && p.ui.drag.is_none()
                && !p.ui.scrub;
        p.ui.hidden &= !p.ui.gallery.active();
        ctx.mouse().show_cursor(!p.ui.hidden || p.ui.pip.is_some());
        p.go_on((now - self.last).as_secs_f64().min(0.1));
        if self.checkpoint.elapsed() > Duration::from_secs(15) && p.playing {
            p.checkpoint();
            self.checkpoint = now
        }
        self.last = now;
    }

    fn handle(
        &mut self,
        p: &mut Player,
        c: &mut WindowCanvas,
        e: Event,
        ctx: &sdl2::Sdl,
        typing: bool,
    ) -> Result<Outcome, String> {
        let before = (self.activity, p.ui.hidden);
        if matches!(
            e,
            Event::MouseMotion { .. }
                | Event::MouseButtonDown { .. }
                | Event::MouseWheel { .. }
                | Event::KeyDown { .. }
        ) {
            self.activity = Instant::now();
            p.ui.hidden = false;
        }
        match p.media_key(&e, c) {
            Ok(false) => (),
            Ok(true) => return Ok(Outcome::Handled),
            Err(e) => {
                p.msg = e;
                return Ok(Outcome::Handled);
            }
        }

        lifecycle::observe(p, &e);
        if let Some(change) = lifecycle::notify(p, &e, &mut self.last) {
            return Ok(change);
        }
        let action = match e {
            Event::KeyDown {
                keycode: Some(k),
                keymod,
                ..
            } => match key(p, c, k, keymod, ctx, typing)? {
                Input::Action(a) => a,
                Input::Exit => return Ok(Outcome::Exit),
                Input::Consumed => return Ok(Outcome::Handled),
            },
            Event::TextInput { text, .. } => {
                text_input(p, &text, typing);
                return Ok(Outcome::Handled);
            }
            Event::Quit { .. } => {
                p.remember();
                return Ok(Outcome::Exit);
            }
            Event::DropFile { filename, .. } => {
                p.ingest(vec![filename.into()], false);
                return Ok(Outcome::Handled);
            }
            _ => match mouse(p, c, e) {
                Some(a) => a,
                None => return Ok(Outcome::Handled),
            },
        };
        self.apply(p, c, action, before);
        Ok(Outcome::Handled)
    }

    fn apply(
        &mut self,
        p: &mut Player,
        c: &mut WindowCanvas,
        action: Action,
        before: (Instant, bool),
    ) {
        if let Err(e) = p.action(action, c) {
            p.msg = e
        }
        if matches!(action, Action::Key(K::Up | K::Down | K::M)) {
            p.watch_volume(true);
            if before.1 {
                // The volume shows by itself, without all of the controls.
                (self.activity, p.ui.hidden) = before
            }
        }
        if matches!(
            action,
            Action::Dialog(_) | Action::Recent(_) | Action::Audio(_) | Action::Track(_)
        ) {
            self.last = Instant::now();
            self.activity = self.last
        }
    }
}

enum Outcome {
    Handled,
    Exit,
    OutputsChanged,
    Redraw,
}
enum Input {
    Action(Action),
    Consumed,
    Exit,
}

fn text_input(p: &mut Player, text: &str, typing: bool) {
    match p.ui.menu {
        Some(Menu::Network) => {
            if p.ui.url.len() + text.len() <= 8192 {
                p.ui.url.push_str(text)
            }
        }
        Some(menu @ (Menu::Name | Menu::Search | Menu::Bookmark)) => {
            p.ui.lib.edit(text, menu);
            p.ui.offset = 0;
        }
        _ if typing && p.ui.sub.query.len() < 160 => {
            p.ui.sub.query.push_str(text);
            p.ui.page = 0;
        }
        _ => (),
    }
}
fn prompt_key(p: &Player, k: K) -> Option<Input> {
    let action = match p.ui.menu? {
        Menu::Decoder(id) => match k {
            K::Escape | K::Return | K::KpEnter => Action::CancelDecoder(id),
            _ => return Some(Input::Consumed),
        },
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
        Menu::Style => p.ui.sub.style_key(k).map(Action::Edit),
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

fn key(
    p: &mut Player,
    c: &WindowCanvas,
    k: K,
    keymod: Mod,
    ctx: &sdl2::Sdl,
    typing: bool,
) -> Result<Input, String> {
    use Menu::{Bookmark, Name, Search};
    let ctrl = keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
    if p.gallery_key(k) || p.preference_key(k, keymod) {
        return Ok(Input::Consumed);
    }
    let shift = keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
    let menu = p.ui.menu;
    if let Some(input) = preview_key(p, k, shift).or_else(|| prompt_key(p, k)) {
        return Ok(input);
    }
    if !ctrl && let Some(a) = p.menu_key(k) {
        return Ok(Input::Action(a));
    }
    match menu {
        Some(Menu::Network) => address_key(p, k, ctrl, ctx),
        Some(m @ (Name | Search | Bookmark)) => Ok(library_key(p, k, m)),
        _ if typing && k != K::Escape => Ok(find(p, k)),
        _ if !ctrl && p.dial_key(k, shift) => Ok(Input::Consumed),
        _ => shortcut(p, c, k, keymod, ctx),
    }
}

fn find(p: &mut Player, key: K) -> Input {
    if key == K::Backspace {
        p.ui.sub.query.pop();
        p.ui.page = 0;
    }
    if key != K::Return {
        return Input::Consumed;
    }
    let jump = |a: &Action| matches!(a, Action::Jump(_) | Action::Sync(_));
    let mut buttons = p.ui.buttons.iter();
    let action = buttons.find_map(|(_, a)| jump(a).then_some(*a));
    Input::Action(action.unwrap_or(Action::Hide))
}

fn shortcut(
    p: &mut Player,
    c: &WindowCanvas,
    k: K,
    keymod: Mod,
    ctx: &sdl2::Sdl,
) -> Result<Input, String> {
    let ctrl = keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
    // Together they are AltGr, which types letters.
    let only = ctrl && !keymod.intersects(Mod::LALTMOD | Mod::RALTMOD);
    if let Some(binding) = p.ui.bindings.lookup(k, ctrl) {
        return Ok(Input::Action(binding));
    }
    if only && p.zoom_key(k) {
        return Ok(Input::Consumed);
    }
    match k {
        K::Escape => Ok(escape(p, c)),
        K::Comma if only => {
            let menu = Menu::Preferences(preferences::Page::Main);
            Ok(Input::Action(Action::Menu(menu)))
        }
        K::Q if only => {
            p.remember();
            Ok(Input::Exit)
        }
        K::V if only => {
            if let Some(text) = paste(ctx)?.filter(|v| v.contains("://")) {
                p.ui.url = text
            }
            Ok(Input::Action(Action::Menu(Menu::Network)))
        }
        _ => Ok(Input::Action(p.shortcut(k, keymod))),
    }
}

fn escape(p: &mut Player, c: &WindowCanvas) -> Input {
    let action = if p.ui.pip.is_some() {
        Action::Key(K::Y)
    } else if p.ui.menu.is_some() {
        Action::Hide
    } else if c.window().fullscreen_state() != FullscreenType::Off {
        Action::Key(K::F)
    } else {
        p.remember();
        return Input::Exit;
    };
    Input::Action(action)
}

fn address_key(p: &mut Player, k: K, ctrl: bool, ctx: &sdl2::Sdl) -> Result<Input, String> {
    let action = match k {
        K::Return => Action::Connect(ctrl),
        K::Escape => {
            p.ui.url.clear();
            Action::Hide
        }
        K::Backspace => {
            if ctrl {
                p.ui.url.clear()
            } else {
                p.ui.url.pop();
            }
            return Ok(Input::Consumed);
        }
        K::V if ctrl => {
            if let Some(text) = paste(ctx)? {
                p.ui.url = text
            }
            return Ok(Input::Consumed);
        }
        _ => return Ok(Input::Consumed),
    };
    Ok(Input::Action(action))
}

fn library_key(p: &mut Player, k: K, menu: Menu) -> Input {
    let action = match k {
        K::Backspace => {
            p.ui.lib.edit("", menu);
            p.ui.offset = 0;
            return Input::Consumed;
        }
        K::Escape => {
            if menu == Menu::Search {
                p.ui.lib.query.clear()
            }
            Action::Hide
        }
        K::Return if menu == Menu::Search => Action::Hide,
        K::Return => Action::Store(menu == Menu::Bookmark),
        _ => return Input::Consumed,
    };
    Input::Action(action)
}

fn mouse(p: &mut Player, c: &mut WindowCanvas, e: Event) -> Option<Action> {
    if p.ui.gallery.active() {
        return p.gallery_mouse(&e);
    }
    match e {
        Event::MouseWheel { y, .. } => {
            let held = c.window().subsystem().sdl().keyboard().mod_state();
            return p.wheel(y, held.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD));
        }
        Event::MouseMotion {
            x, y, mousestate, ..
        } => {
            motion(p, c, x, y, mousestate.left());
        }
        Event::MouseButtonDown {
            x,
            y,
            clicks,
            mouse_btn: sdl2::mouse::MouseButton::Left,
            ..
        } => return press(p, x, y, clicks),
        Event::Window {
            win_event: sdl2::event::WindowEvent::FocusLost,
            ..
        } => p.let_go(),
        Event::MouseButtonUp { x, y, .. } => return release(p, x, y),
        _ => (),
    }
    None
}

fn decoder_click(id: u64, hit: Option<Action>, clicks: u8) -> Option<Action> {
    match hit {
        Some(Action::Consent(..)) if clicks != 1 => None,
        Some(Action::Consent(..) | Action::CancelDecoder(_)) => hit,
        Some(Action::Keep) => None,
        _ => Some(Action::CancelDecoder(id)),
    }
}

fn press(p: &mut Player, x: i32, y: i32, clicks: u8) -> Option<Action> {
    if let Some(Menu::Decoder(id)) = p.ui.menu {
        return decoder_click(id, p.hit(x, y), clicks);
    }
    p.ui.beside.nav.pointer();
    let double = clicks.is_multiple_of(2);
    match p.press_film(x, y, clicks).or_else(|| p.hit(x, y)) {
        Some(Action::Line) => p.grab_line((x, y), double),
        Some(Action::Slide(dial)) => p.grab(dial, (x, y), double),
        Some(Action::Track(i)) => {
            p.ui.drag = Some(i);
            p.ui.hover = Some(i);
        }
        Some(Action::Volume) => {
            let mut buttons = p.ui.buttons.iter();
            let area = buttons.find(|b| matches!(b.1, Action::Volume));
            p.ui.dial = area.map(|(r, _)| (r.x() + 4, r.width() as i32 - 8));
            p.slide(x);
        }
        Some(a @ (Action::Seek | Action::Interval)) => {
            p.grab_track(a, x, clicks);
        }
        Some(a) => return Some(a),
        None => return Some(Action::Hide),
    }
    None
}

fn release(p: &mut Player, x: i32, y: i32) -> Option<Action> {
    let drag = p.ui.drag;
    p.let_go();
    let (Some(i), Some(Action::Track(j))) = (drag, p.hit(x, y)) else {
        return None;
    };
    if i == j {
        return Some(Action::Track(i));
    }
    p.reorder(i, j);
    None
}

fn motion(p: &mut Player, c: &mut WindowCanvas, x: i32, y: i32, left: bool) {
    p.ui.beside.nav.pointer();
    p.ui.mouse = (x, y);
    if left && p.pan_image(x, y) {
        return;
    }
    if left {
        p.slide(x)
    } else {
        p.let_go();
        if let Some(menu) = p.next_title(x, y)
            && let Err(e) = p.action(Action::Menu(menu), c)
        {
            p.msg = e
        }
    }
    p.pull(x, y);
    if p.ui.scrub {
        p.scrub(x)
    }
    if p.ui.drag.is_some() {
        p.ui.hover = match p.hit(x, y) {
            Some(Action::Track(i)) => Some(i),
            _ => None,
        }
    }
}

fn refresh_outputs(p: &mut Player) {
    if matches!(p.ui.menu, Some(Menu::Audio | Menu::Devices)) {
        p.refresh_devices();
    }
}

pub fn run(mut p: Player, mut c: WindowCanvas, ctx: sdl2::Sdl, f: Font) -> Result<(), String> {
    let private = startup(&mut p);
    let creator = c.texture_creator();
    p.ui.detect_renderer(&c);
    let mut surface = view::Surface::new(&creator);
    let mut events = ctx.event_pump()?;
    #[cfg(windows)]
    let _timer = modal::Timer::start();
    let video = ctx.video()?;
    let input = video.text_input();
    let last = Instant::now();

    let mut timing = Timing {
        last,
        activity: last,
        checkpoint: last,
    };
    let mut drawn = false;
    let mut controls = integration::Controls::start(private);
    let mut awake = awake::Awake::default();
    'window: loop {
        let cycle = Instant::now();
        #[cfg(test)]
        restless::beat(&mut p);
        p.ui.health.pulse("background tasks");
        if !controls.tick(&mut p, &mut c) {
            break;
        }
        awake.update(p.need(), &video);

        if !poll(&mut p, &mut c) {
            break;
        }
        let typing = mode(&mut p, &c, &input);
        p.update_menu(cycle);
        p.ui.health.pulse("drawing");
        if let Err(e) = view::present(&mut surface, &mut c, &f, &mut p) {
            // Windows takes the card away for a while when it locks the
            // screen or another program fills it. Begin anew until it is back.
            if !drawn {
                return Err(e);
            }
            surface = view::Surface::new(&creator)
        } else {
            drawn = true
        }
        p.ui.health.pulse("events");
        let list = modal::collect(&mut events, &mut || {
            p.ui.health.pulse("window move");
            let now = Instant::now();
            p.go_on((now - timing.last).as_secs_f64().min(0.1));
            timing.last = now;
            if view::present(&mut surface, &mut c, &f, &mut p).is_err() {
                surface = view::Surface::new(&creator)
            }
        });
        #[cfg(test)]
        let list = restless::focus::inject(list);
        let mut outputs_changed = false;
        for e in list.into_iter().map(zoom::event) {
            match timing.handle(&mut p, &mut c, e, &ctx, typing)? {
                Outcome::Handled => (),
                Outcome::Exit => break 'window,
                Outcome::OutputsChanged => outputs_changed = true,
                Outcome::Redraw => {
                    p.reset_display(&c);
                    surface = view::Surface::new(&creator)
                }
            }
        }
        if outputs_changed {
            refresh_outputs(&mut p);
        }

        p.ui.health.pulse("playback");
        timing.advance(&mut p, &ctx);
        finish_cycle(&p, cycle);
    }
    p.session_close();
    Ok(())
}

#[cfg(test)]
mod tests;
