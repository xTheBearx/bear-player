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
    if p.ui.lib.exit {
        p.remember();
        return false;
    }
    if let Some((when, id, session)) = p.ui.keyboard.consent
        && when.elapsed() >= Duration::from_millis(550)
    {
        p.ui.keyboard.consent = None;
        if p.ui.menu == Some(Menu::Decoder(id)) {
            let _ = p.action(Action::Consent(id, session), c);
        }
    }
    p.ui.fit.update(c, p.ui.history.size, p.ui.pip.is_some());
    let (w, h) = zoom::size(c).unwrap_or((1100, 680));
    p.storage_tick();
    p.session_tick();
    p.gallery_tick();
    p.segment_tick();
    p.analysis_tick();
    p.tile_tick();
    p.warm_images();
    p.poll_sidecars();
    p.poll_diagnostics();
    p.refresh_folder();
    p.ui.servers.poll();
    if let Some(started) = p.poll_update() {
        if started {
            p.remember();
            return false;
        }
        p.msg = p.ui.updates.message.clone();
    }
    if let Some(message) = p.ui.defaults.poll() {
        p.note_result(message.is_ok(), message.unwrap_or_else(|error| error));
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
        if blocks_background(&p.ui, &e) {
            return Ok(Outcome::Handled);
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
        if p.manual_event(&e, c)? {
            return Ok(Outcome::Handled);
        }
        let pointer = matches!(e, Event::MouseButtonDown { .. });
        let action = match e {
            Event::KeyDown {
                keycode: Some(k),
                keymod,
                ..
            } => match key(p, c, k, keymod, ctx, typing)? {
                Input::Action(a) => a,
                Input::Consumed => return Ok(Outcome::Handled),
            },
            Event::TextInput { text, .. } => {
                text_input(p, &text, typing);
                return Ok(Outcome::Handled);
            }
            Event::Quit { .. } if !p.confirm_exit(false) => {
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
        if pointer {
            p.ui.animate_choice(action);
        }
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

// A whole batch of SDL events can arrive between presentations. A previous
// frame's targets may belong to a queue now covered by a dialog, or a
// dialog that has already gone away.
fn blocks_background(ui: &Desktop, event: &Event) -> bool {
    match event {
        Event::MouseButtonDown { .. }
        | Event::MouseButtonUp { .. }
        | Event::MouseMotion { .. }
        | Event::MouseWheel { .. } => {
            ui.input_owner != ui.menu
                && (ui.input_owner.is_some_and(view::modal) || ui.menu.is_some_and(view::modal))
        }
        Event::DropFile { .. } => ui.menu.is_some_and(view::modal),
        Event::KeyDown { repeat: true, .. } if matches!(ui.menu, Some(Menu::Decoder(_))) => true,
        Event::KeyDown {
            keycode: Some(K::AudioPlay | K::AudioStop | K::AudioPrev | K::AudioNext),
            ..
        } => ui.menu.is_some_and(view::modal),
        _ => false,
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
}

fn text_input(p: &mut Player, text: &str, active: bool) {
    if p.ui.menu == Some(Menu::Style) {
        p.ui.sub.style_text(text);
        return;
    }
    if matches!(p.ui.menu, Some(Menu::Preferences(_))) {
        p.preference_text(text);
        return;
    }
    let focus = p.ui.focused_control();
    if active && typing(p.ui.menu) && matches!(focus, None | Some((_, Action::Field))) {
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
    _typing: bool,
) -> Result<Input, String> {
    let ctrl = keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
    if p.gallery_key(k) || p.preference_key(k, keymod) {
        return Ok(Input::Consumed);
    }
    let shift = keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
    let menu = p.ui.menu;
    if !ctrl
        && !keymod.intersects(Mod::LALTMOD | Mod::RALTMOD)
        && let Some(action) = p.queue_key(k, shift)
    {
        return Ok(Input::Action(action));
    }
    if !ctrl && let Some(action) = p.focus_key(k, shift) {
        return Ok(Input::Action(action));
    }
    if let Some(input) = preview_key(p, k, shift).or_else(|| prompt_key(p, k)) {
        return Ok(input);
    }
    if !ctrl && let Some(a) = p.menu_key(k) {
        return Ok(Input::Action(a));
    }
    match menu {
        Some(m) if typing(Some(m)) => field_key(p, k, keymod, ctx),
        Some(m) if view::modal(m) => Ok(match k {
            K::Escape => Input::Action(Action::Hide),
            _ => Input::Consumed,
        }),
        _ if !ctrl && p.dial_key(k, shift) => Ok(Input::Consumed),
        _ => Ok(shortcut(p, c, k, keymod)),
    }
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

fn submit(p: &Player, ctrl: bool) -> Input {
    let action = match p.ui.menu {
        Some(Menu::Network) => Action::Connect(ctrl),
        Some(Menu::Search) => Action::Hide,
        Some(Menu::Name) => Action::Store(false),
        Some(Menu::Bookmark) => Action::Store(true),
        _ => return select_match(p),
    };
    Input::Action(action)
}

fn close_field(ui: &mut Desktop) -> Input {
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

fn mouse(p: &mut Player, c: &mut WindowCanvas, e: Event) -> Option<Action> {
    if p.ui.gallery.active() {
        return p.gallery_mouse(&e);
    }
    if let Some(action) = p.window_input(&e, c) {
        return Some(action);
    }
    match e {
        Event::MouseWheel { y, .. } => {
            let held = c.window().subsystem().sdl().keyboard().mod_state();
            return p.wheel(y, held.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD));
        }
        Event::MouseMotion {
            x, y, mousestate, ..
        } => {
            if mousestate.middle() && p.pan_image(x, y) {
                return None;
            }
            motion(p, c, x, y, mousestate.left());
        }
        Event::MouseButtonDown {
            x,
            y,
            mouse_btn: sdl2::mouse::MouseButton::Middle,
            ..
        } if p.on_film(x, y) => {
            p.let_go();
            p.ui.picture.grab_photo(x, y);
        }
        Event::MouseButtonDown {
            x,
            y,
            clicks,
            mouse_btn: sdl2::mouse::MouseButton::Left,
            ..
        } => {
            if p.ui.menu.is_none()
                && let Some(Action::Track(i)) = p.hit(x, y)
            {
                let held = c.window().subsystem().sdl().keyboard().mod_state();
                return p.row_click(i, held, clicks == 2);
            }
            p.ui.rows.active = false;
            return press(p, x, y, clicks);
        }
        Event::MouseButtonDown {
            x,
            y,
            mouse_btn: sdl2::mouse::MouseButton::Right,
            ..
        } => return p.context_menu(x, y),
        Event::Window {
            win_event: sdl2::event::WindowEvent::FocusLost,
            ..
        } => {
            p.ui.keyboard.consent = None;
            p.let_go();
        }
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
        p.ui.keyboard.consent = None;
        let choice = decoder_click(id, p.hit(x, y), clicks);
        if let Some(Action::Consent(_, session)) = choice {
            p.ui.keyboard.consent = Some((Instant::now(), id, session));
            return None;
        }
        return choice;
    }
    p.ui.pointer_focus(x, y);
    p.ui.beside.nav.pointer();
    let double = clicks.is_multiple_of(2);
    match p.press_film(x, y, clicks).or_else(|| p.hit(x, y)) {
        Some(Action::Field) => p.ui.editor.point(x, false),
        Some(Action::Line) => p.grab_line((x, y), double),
        Some(Action::Slide(dial)) => p.grab(dial, (x, y), double),
        Some(a @ Action::Track(_)) => return Some(a),
        Some(Action::Scroll(first, shown, all)) => p.ui.grab_scroll((x, y), (first, shown, all)),
        Some(Action::Volume) if double => {
            p.ui.dial = None;
            p.volume = 0.8;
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
        return None;
    }
    p.record_edit();
    p.ui.rows = Default::default();
    p.reorder(i, j);
    None
}

fn motion(p: &mut Player, c: &mut WindowCanvas, x: i32, y: i32, left: bool) {
    p.ui.beside.nav.pointer();
    p.ui.mouse = (x, y);
    if left && p.ui.drag_to(y) {
        return;
    }
    if left && p.ui.editor.dragging {
        p.ui.editor.point(x, true);
        return;
    }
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
    let _appearance = look::observe();
    p.restore_layout(&mut c);
    let creator = c.texture_creator();
    p.ui.detect_renderer(&c);
    let mut surface = view::Surface::new(&creator);
    let mut reader = access::Bridge::new(&mut c);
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
        if !controls.tick(&mut p, &mut c) && p.confirm_exit(false) {
            break;
        }
        awake.update(p.need(), &video);

        if !poll(&mut p, &mut c) {
            break;
        }
        let typing = mode(&mut p, &c, &input);
        p.remember_layout(&c);
        p.update_menu(cycle);
        reader.begin(&mut p);
        p.ui.health.pulse("drawing");
        if let Err(e) = view::present(&mut surface, &mut c, &f, &mut p) {
            // Windows takes the card away for a while when it locks the
            // screen or another program fills it. Begin anew until it is back.
            if !drawn {
                return Err(e);
            }
            surface = view::Surface::new(&creator)
        } else {
            reader.publish(&mut c, &mut p);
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
    p.save_layout();
    p.session_close();
    p.end_storage()
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::dialog_actions;
