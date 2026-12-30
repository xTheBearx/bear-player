//! Drive playback, window events and frame pacing on the SDL thread.

use super::*;

use sdl2::keyboard::Mod;

fn startup(p: &mut Player) -> bool {
    let private = std::env::args_os().any(|s| s == "--private");
    let portable = std::env::args_os().any(|s| s == "--portable");
    if !private {
        let old;
        (p.ui.history, old) = History::read(portable);
        // The default device stays if it does not take that many.
        let channels = p.ui.history.channels;
        if channels != p.audio.wanted() {
            let _ = p.audio.switch(None, channels);
        }
        if old {
            p.msg = "Recently played files are no longer kept unless you turn that on under Recent"
                .into();
            p.store()
        }
        if let Some(dir) = p.ui.history.file.as_ref().and_then(|p| p.parent()) {
            let _ = bear_player::set_index_directory(dir.join("indexes"));
            if let Ok(text) = fs::read_to_string(dir.join("bindings.txt")) {
                match bindings::Bindings::parse(&text) {
                    Ok(keys) => p.ui.bindings = keys,
                    Err(e) => p.msg = e,
                }
            }
        }
    }
    let args = std::env::args_os()
        .skip(1)
        .filter(|s| {
            s != "--private" && s != "--portable" && s != "--scan" && s != "--compatibility"
        })
        // Those of a test are not for the player.
        .filter(|_| !cfg!(test))
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    if !args.is_empty() {
        p.ingest(args, true)
    }

    private
}

fn paste(ctx: &sdl2::Sdl) -> Result<Option<String>, String> {
    let text = ctx.video()?.clipboard().clipboard_text().ok();
    let text = text.filter(|v| v.len() <= 8192);
    Ok(text.map(|v| v.trim().to_owned()))
}

fn poll(p: &mut Player, c: &mut WindowCanvas) -> bool {
    p.ui.fit.update(c, p.ui.history.size, p.ui.pip.is_some());
    let (w, h) = zoom::size(c).unwrap_or((1100, 680));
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

fn typing(menu: Option<Menu>) -> bool {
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
            Event::RenderTargetsReset { .. } | Event::RenderDeviceReset { .. } => {
                return Ok(Outcome::Redraw);
            }
            Event::AudioDeviceAdded {
                iscapture: false, ..
            } => {
                p.revive();
                return Ok(Outcome::OutputsChanged);
            }
            Event::AudioDeviceRemoved {
                iscapture: false, ..
            } => return Ok(Outcome::OutputsChanged),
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
fn key(
    p: &mut Player,
    c: &WindowCanvas,
    k: K,
    keymod: Mod,
    ctx: &sdl2::Sdl,
    typing: bool,
) -> Result<Input, String> {
    let ctrl = keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
    let shift = keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
    let menu = p.ui.menu;
    let action = match menu {
        Some(Menu::Playlist) if k == K::Escape => Action::Hide,
        Some(Menu::Playlist) if k == K::Return => {
            if p.ui
                .pending_playlist
                .as_ref()
                .is_some_and(playlist::Pending::has_local)
            {
                Action::Playlist(playlist::Choice::Local)
            } else {
                Action::Hide
            }
        }
        Some(Menu::Network) => return address_key(p, k, ctrl, ctx),
        Some(menu @ (Menu::Name | Menu::Search | Menu::Bookmark)) => {
            return Ok(library_key(p, k, menu));
        }
        _ if typing && k != K::Escape => {
            if k == K::Backspace {
                p.ui.sub.query.pop();
                p.ui.page = 0;
            }
            if k == K::Return {
                p.ui.buttons
                    .iter()
                    .find_map(|(_, a)| matches!(a, Action::Jump(_) | Action::Sync(_)).then_some(*a))
                    .unwrap_or(Action::Hide)
            } else {
                return Ok(Input::Consumed);
            }
        }
        _ if !ctrl && p.dial_key(k, shift) => return Ok(Input::Consumed),
        _ => return shortcut(p, c, k, keymod, ctx),
    };
    Ok(Input::Action(action))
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
    let action = if let Some(binding) = p.ui.bindings.lookup(k, ctrl) {
        binding
    } else {
        match k {
            K::Escape if p.ui.pip.is_some() => Action::Key(K::Y),
            K::Escape if p.ui.menu.is_some() => Action::Hide,
            K::Escape if c.window().fullscreen_state() != FullscreenType::Off => Action::Key(K::F),
            K::Escape => {
                p.remember();
                return Ok(Input::Exit);
            }
            K::Q if only => {
                p.remember();
                return Ok(Input::Exit);
            }
            K::V if only => {
                if let Some(text) = paste(ctx)?.filter(|v| v.contains("://")) {
                    p.ui.url = text
                }
                Action::Menu(Menu::Network)
            }
            _ => p.shortcut(k, keymod),
        }
    };
    Ok(Input::Action(action))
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
    let action = match e {
        Event::MouseWheel { y, .. } => return wheel(p, y),
        Event::MouseMotion {
            x, y, mousestate, ..
        } => {
            motion(p, c, x, y, mousestate.left());
            return None;
        }
        Event::MouseButtonDown {
            x,
            y,
            clicks,
            mouse_btn: sdl2::mouse::MouseButton::Left,
            ..
        } => match p.press_film(x, y, clicks).or_else(|| p.hit(x, y)) {
            Some(Action::Line) => {
                p.grab_line((x, y), clicks % 2 == 0);
                return None;
            }
            Some(Action::Slide(dial)) => {
                p.grab(dial, (x, y), clicks % 2 == 0);
                return None;
            }
            Some(Action::Track(i)) => {
                p.ui.drag = Some(i);
                p.ui.hover = Some(i);
                return None;
            }
            Some(Action::Volume) => {
                let area = p.ui.buttons.iter().find(|b| matches!(b.1, Action::Volume));
                p.ui.dial = area.map(|(r, _)| (r.x() + 4, r.width() as i32 - 8));
                p.slide(x);
                return None;
            }
            Some(Action::Seek) => {
                p.ui.scrub = true;
                p.scrub(x);
                return None;
            }
            Some(a) => a,
            None => Action::Hide,
        },
        Event::Window {
            win_event: sdl2::event::WindowEvent::FocusLost,
            ..
        } => {
            p.let_go();
            return None;
        }
        Event::MouseButtonUp { x, y, .. } => {
            let drag = p.ui.drag;
            p.let_go();
            if let Some(i) = drag
                && let Some(Action::Track(j)) = p.hit(x, y)
            {
                if i != j {
                    p.reorder(i, j);
                    return None;
                }
                Action::Track(i)
            } else {
                return None;
            }
        }
        _ => return None,
    };

    Some(action)
}

fn wheel(p: &mut Player, y: i32) -> Option<Action> {
    let action = match y {
        _ if y != 0 && matches!(p.hit(p.ui.mouse.0, p.ui.mouse.1), Some(Action::Volume)) => {
            Action::Key(if y > 0 { K::Up } else { K::Down })
        }
        _ if p.ui.menu.is_none() && p.ui.bindings.wheel(y).is_some() => {
            p.ui.bindings.wheel(y).unwrap()
        }
        _ if y != 0 && p.on_film(p.ui.mouse.0, p.ui.mouse.1) => {
            Action::Key(if y > 0 { K::Up } else { K::Down })
        }
        _ if p.ui.menu.is_some() && p.roll(y) => return None,
        _ => {
            if p.ui.menu.is_some() {
                // The view limits this to the length of the menu.
                p.ui.page = p.ui.page.saturating_add_signed(-(y as isize))
            } else if p.ui.over.unwrap_or(p.ui.facts && !p.ui.full) {
                // The view limits this to the length of the text.
                p.ui.scroll = p.ui.scroll.saturating_add_signed(-3 * y as isize)
            } else {
                // The view limits this to the length of the list.
                p.ui.offset = p.ui.offset.saturating_add_signed(-(y as isize))
            }
            return None;
        }
    };
    Some(action)
}

fn motion(p: &mut Player, c: &mut WindowCanvas, x: i32, y: i32, left: bool) {
    p.ui.mouse = (x, y);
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

pub fn run(mut p: Player, mut c: WindowCanvas, ctx: sdl2::Sdl, f: Font) -> Result<(), String> {
    let private = startup(&mut p);
    let creator = c.texture_creator();
    p.ui.card = view::capable(&c);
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
    loop {
        let cycle = Instant::now();
        #[cfg(test)]
        restless::beat(&mut p);
        if !controls.tick(&mut p, &mut c) {
            return Ok(());
        }
        awake.update(p.need(), &video);

        if !poll(&mut p, &mut c) {
            return Ok(());
        }
        let typing = typing(p.ui.menu);
        if typing && !input.is_active() {
            input.start()
        } else if !typing && input.is_active() {
            input.stop()
        }
        let full = p.ui.pip.is_none() && c.window().fullscreen_state() != FullscreenType::Off;
        if full != p.ui.full {
            p.ui.full = full;
            p.ui.over = None
        }
        p.point(cycle);
        p.listen(cycle);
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
        let list = modal::collect(&mut events, &mut || {
            let now = Instant::now();
            p.go_on((now - timing.last).as_secs_f64().min(0.1));
            timing.last = now;
            if view::present(&mut surface, &mut c, &f, &mut p).is_err() {
                surface = view::Surface::new(&creator)
            }
        });
        let mut outputs_changed = false;
        for e in list.into_iter().map(zoom::event) {
            match timing.handle(&mut p, &mut c, e, &ctx, typing)? {
                Outcome::Handled => (),
                Outcome::Exit => return Ok(()),
                Outcome::OutputsChanged => outputs_changed = true,
                Outcome::Redraw => surface = view::Surface::new(&creator),
            }
        }
        if outputs_changed && p.ui.menu == Some(Menu::Devices) {
            p.refresh_devices();
        }

        timing.advance(&mut p, &ctx);
        if !p.ui.behind {
            pace(cycle)
        }
    }
}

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
