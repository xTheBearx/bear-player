//! Drive playback, window events and frame pacing on the SDL thread.

use super::*;

use sdl2::keyboard::Mod;
use sdl2::mouse::MouseButton;
type Hit = Option<Action>;

mod driver;
mod keyboard;
mod lifecycle;
mod pacing;
mod redraw;
#[cfg(test)]
use keyboard::{close_field, submit};
use keyboard::{key, text_input};
use lifecycle::{mode, startup};

fn paste(ctx: &sdl2::Sdl) -> Result<Option<String>, String> {
    let text = ctx.video()?.clipboard().clipboard_text().ok();
    let text = text.filter(|v| v.len() <= 8192);
    Ok(text.map(|v| v.trim().to_owned()))
}

fn poll(p: &mut Player, c: &mut WindowCanvas) -> bool {
    if !p.ui.lib.exit {
        // Dismissing a picker can release a deferred import. A saved
        // playlist may also complete a pending quit in this same pass.
        p.answer();
        p.storage_tick();
    }
    if p.ui.lib.exit {
        p.remember();
        return false;
    }
    finish_consent(p, c);
    p.ui.fit.update(c, p.ui.history.size, p.ui.pip.is_some());
    let (w, h) = zoom::size(c).unwrap_or((1100, 680));
    p.session_tick();
    p.gallery_tick();
    p.segment_tick();
    p.analysis_tick();
    p.poll_sidecars();
    p.poll_diagnostics();
    p.refresh_folder();
    p.ui.servers.poll();
    if !poll_dialogs(p) {
        return false;
    }
    p.update_capture(w, h);
    p.update_mend();

    true
}

fn finish_consent(p: &mut Player, c: &mut WindowCanvas) {
    if let Some((when, id, session)) = p.ui.keyboard.consent
        && when.elapsed() >= Duration::from_millis(550)
    {
        p.ui.keyboard.consent = None;
        if p.ui.menu == Some(Menu::Decoder(id)) {
            let _ = p.action(Action::Consent(id, session), c);
        }
    }
}

fn poll_dialogs(p: &mut Player) -> bool {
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
    true
}

pub(super) fn typing(menu: Option<Menu>) -> bool {
    use Menu::{Align, Bookmark, Commands, Find, Name, Network, Search};
    matches!(
        menu,
        Some(Network | Find | Align | Name | Search | Bookmark | Commands)
    )
}

struct Timing {
    last: Instant,
    activity: Instant,
    checkpoint: Instant,
}

impl Timing {
    fn new(last: Instant) -> Self {
        Self {
            last,
            activity: last,
            checkpoint: last,
        }
    }

    fn hide_controls(&self, p: &Player) -> bool {
        (p.ui.pip.is_some()
            || p.ui.full
                && p.playing
                && p.ui.over.is_none()
                && self.activity.elapsed() > Duration::from_secs(3)
                && p.ui.menu.is_none()
                && p.ui.drag.is_none()
                && !p.ui.scrub)
            && !p.ui.gallery.active()
    }
    fn advance(&mut self, p: &mut Player, ctx: &sdl2::Sdl) {
        p.watch_volume(false);
        let now = Instant::now();
        p.ui.hidden = self.hide_controls(p);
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
        context: (&sdl2::Sdl, bool),
    ) -> Result<Outcome, String> {
        let before = (self.activity, p.ui.hidden);
        self.activity(p, &e);
        if let Some(change) = self.filter(p, c, &e)? {
            return Ok(change);
        }
        let pointer = matches!(e, Event::MouseButtonDown { .. });
        let action = match Self::dispatch(p, c, e, context)? {
            Input::Action(a) => a,
            Input::Consumed => return Ok(Outcome::Handled),
            Input::Exit => return Ok(Outcome::Exit),
        };
        if pointer {
            p.ui.animate_choice(action);
        }
        self.apply(p, c, action, before);
        Ok(Outcome::Handled)
    }

    fn activity(&mut self, p: &mut Player, e: &Event) {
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
    }

    fn filter(
        &mut self,
        p: &mut Player,
        c: &mut WindowCanvas,
        e: &Event,
    ) -> Result<Option<Outcome>, String> {
        if blocks_background(&p.ui, e) {
            return Ok(Some(Outcome::Handled));
        }
        match p.media_key(e, c) {
            Ok(false) => (),
            Ok(true) => return Ok(Some(Outcome::Handled)),
            Err(e) => {
                p.msg = e;
                return Ok(Some(Outcome::Handled));
            }
        }

        lifecycle::observe(p, e);
        if let Some(change) = lifecycle::notify(p, e, &mut self.last) {
            return Ok(Some(change));
        }
        if p.manual_event(e, c)? {
            return Ok(Some(Outcome::Handled));
        }
        Ok(None)
    }

    fn dispatch(
        p: &mut Player,
        c: &mut WindowCanvas,
        e: Event,
        (ctx, typing): (&sdl2::Sdl, bool),
    ) -> Result<Input, String> {
        let result = match e {
            Event::KeyDown {
                keycode: Some(k),
                keymod,
                ..
            } => return key(p, c, (k, keymod), ctx),
            Event::TextInput { text, .. } => {
                text_input(p, &text, typing);
                Input::Consumed
            }
            Event::Quit { .. } if p.confirm_exit(false) => {
                p.remember();
                Input::Exit
            }
            Event::Quit { .. } => Input::Consumed,
            Event::DropFile { filename, .. } => {
                p.ingest(vec![filename.into()], false);
                Input::Consumed
            }
            _ => mouse(p, c, e).map_or(Input::Consumed, Input::Action),
        };
        Ok(result)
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
    let modal = ui.menu.is_some_and(view::modal);
    let previous = ui.input_owner.is_some_and(view::modal);
    let changed = ui.input_owner != ui.menu && (previous || modal);
    let grant = matches!(ui.menu, Some(Menu::Decoder(_)));

    match event {
        Event::MouseButtonDown { .. }
        | Event::MouseButtonUp { .. }
        | Event::MouseMotion { .. }
        | Event::MouseWheel { .. } => changed,
        Event::DropFile { .. } => ui.menu.is_some_and(view::modal),
        Event::KeyDown { repeat: true, .. } if grant => true,
        Event::KeyDown {
            keycode: Some(k), ..
        } => modal && media_key(*k),
        _ => false,
    }
}

fn media_key(k: K) -> bool {
    matches!(k, K::AudioPlay | K::AudioStop | K::AudioPrev | K::AudioNext)
}

enum Outcome {
    Handled,
    Exit,
    OutputsChanged,
    Redraw,
}
enum Input {
    Exit,
    Action(Action),
    Consumed,
}

fn mouse(p: &mut Player, c: &mut WindowCanvas, e: Event) -> Option<Action> {
    if p.ui.gallery.active() {
        return p.gallery_mouse(&e);
    }
    if let Some(action) = p.window_input(&e, zoom::size(c).ok()?.0) {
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
            if !mousestate.middle() || !p.pan_image(x, y) {
                motion(p, c, (x, y), mousestate.left());
            }
        }
        _ => return pointer_button(p, c, e),
    }
    None
}

fn pointer_button(p: &mut Player, c: &WindowCanvas, e: Event) -> Hit {
    match e {
        Event::MouseButtonDown {
            x,
            y,
            clicks,
            mouse_btn,
            ..
        } => {
            let held = c.window().subsystem().sdl().keyboard().mod_state();
            return button_press(p, (x, y), (mouse_btn, clicks), held);
        }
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

fn button_press(
    p: &mut Player,
    (x, y): (i32, i32),
    (kind, clicks): (MouseButton, u8),
    held: Mod,
) -> Hit {
    match kind {
        MouseButton::Middle if p.on_film(x, y) => {
            p.let_go();
            p.ui.picture.grab_photo(x, y);
        }
        MouseButton::Left => {
            if p.ui.menu.is_none()
                && let Some(Action::Track(i)) = p.hit(x, y)
            {
                return p.row_click(i, (held, clicks == 2));
            }
            p.ui.rows.active = false;
            return press(p, x, y, clicks);
        }
        MouseButton::Right => return p.context_menu(x, y),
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
        return confirm_press(p, id, p.hit(x, y), clicks);
    }
    p.ui.pointer_focus(x, y);
    p.ui.beside.nav.pointer();
    let double = clicks.is_multiple_of(2);
    match p.press_film(x, y, clicks).or_else(|| p.hit(x, y)) {
        Some(Action::Field) => p.ui.editor.point(x, false),
        Some(Action::Line) => p.grab_line((x, y), double),
        Some(Action::Slide(dial)) => p.grab(dial, (x, y), double),
        Some(Action::Scroll(first, shown, all)) => {
            p.ui.grab_scroll((x, y), (first, shown, all));
        }
        Some(Action::Volume) => grab_volume(p, x, double),
        Some(a @ (Action::Seek | Action::Interval)) => {
            p.grab_track(a, x, clicks);
        }
        Some(a) => return p.ui.commands.painted(a),
        None => return Some(Action::Hide),
    }
    None
}

fn confirm_press(p: &mut Player, id: u64, hit: Hit, clicks: u8) -> Hit {
    p.ui.keyboard.consent = None;
    let choice = decoder_click(id, hit, clicks);
    if let Some(Action::Consent(_, session)) = choice {
        p.ui.keyboard.consent = Some((Instant::now(), id, session));
        return None;
    }
    choice
}

fn grab_volume(p: &mut Player, x: i32, double: bool) {
    p.ui.dial = None;
    if double {
        p.volume = 0.8;
        return;
    }
    let mut buttons = p.ui.buttons.iter();
    let area = buttons.find(|b| matches!(b.1, Action::Volume));
    p.ui.dial = area.map(|(r, _)| (r.x() + 4, r.width() as i32 - 8));
    p.slide(x);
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

fn motion(p: &mut Player, c: &mut WindowCanvas, (x, y): (i32, i32), left: bool) {
    p.ui.beside.nav.pointer();
    p.ui.mouse = (x, y);
    if left && drag(p, x, y) {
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

fn drag(p: &mut Player, x: i32, y: i32) -> bool {
    if p.ui.drag_to(y) {
        return true;
    }
    if p.ui.editor.dragging {
        p.ui.editor.point(x, true);
        return true;
    }
    p.pan_image(x, y)
}

fn refresh_outputs(p: &mut Player) {
    if matches!(p.ui.menu, Some(Menu::Audio | Menu::Devices)) {
        p.refresh_devices();
    }
}

pub fn run(mut p: Player, mut c: WindowCanvas, ctx: sdl2::Sdl, f: Font) -> Result<(), String> {
    let private = startup(&mut p);
    p.ui.appearance = look::observe();
    p.restore_layout(&mut c);
    // The accessibility bridge shows the hidden Windows window in Driver::new.
    #[cfg(windows)]
    p.ui.sync_title_bar(c.window());
    let creator = c.texture_creator();
    p.ui.detect_renderer(&c);
    let mut driver = driver::Driver::new(ctx, &creator, private, &mut c)?;
    while driver.step(&mut p, &mut c, &f)? {}
    p.save_layout();
    p.session_close();
    p.end_storage()
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::dialog_actions;
