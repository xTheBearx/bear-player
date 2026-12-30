//! Drive playback, window events and frame pacing on the SDL thread.

use super::*;

pub fn run(mut p: Player, mut c: WindowCanvas, ctx: sdl2::Sdl, f: Font) -> Result<(), String> {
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
    let creator = c.texture_creator();
    p.ui.card = view::capable(&c);
    let mut surface = view::Surface::new(&creator);
    let mut events = ctx.event_pump()?;
    #[cfg(windows)]
    let _timer = modal::Timer::start();
    let video = ctx.video()?;
    let input = video.text_input();
    let mut last = Instant::now();
    let mut activity = last;
    let copied = || -> Result<Option<String>, String> {
        let text = ctx.video()?.clipboard().clipboard_text().ok();
        let text = text.filter(|v| v.len() <= 8192);
        Ok(text.map(|v| v.trim().to_owned()))
    };
    let mut checkpoint = last;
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
        p.ui.fit
            .update(&mut c, p.ui.history.size, p.ui.pip.is_some());
        let (w, h) = zoom::size(&c).unwrap_or((1100, 680));
        p.poll_sidecars();
        p.refresh_folder();
        p.ui.servers.poll();
        if let Some(started) = p.ui.updates.poll() {
            if started {
                p.remember();
                return Ok(());
            }
            p.msg = p.ui.updates.message.clone();
        }
        if let Some(message) = p.ui.defaults.poll() {
            p.msg = message;
        }
        p.update_capture(w, h);
        p.update_mend();
        p.answer();
        let typing = matches!(
            p.ui.menu,
            Some(
                Menu::Network
                    | Menu::Find
                    | Menu::Align
                    | Menu::Name
                    | Menu::Search
                    | Menu::Bookmark
            )
        );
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
            p.go_on((now - last).as_secs_f64().min(0.1));
            last = now;
            if view::present(&mut surface, &mut c, &f, &mut p).is_err() {
                surface = view::Surface::new(&creator)
            }
        });
        let mut outputs_changed = false;
        for e in list.into_iter().map(zoom::event) {
            let before = (activity, p.ui.hidden);
            if matches!(
                e,
                Event::MouseMotion { .. }
                    | Event::MouseButtonDown { .. }
                    | Event::MouseWheel { .. }
                    | Event::KeyDown { .. }
            ) {
                activity = Instant::now();
                p.ui.hidden = false;
            }
            match p.media_key(&e, &mut c) {
                Ok(false) => (),
                Ok(true) => continue,
                Err(e) => {
                    p.msg = e;
                    continue;
                }
            }
            let action = match e {
                Event::KeyDown {
                    keycode: Some(K::Escape),
                    ..
                } if p.ui.menu == Some(Menu::Playlist) => Action::Hide,
                Event::KeyDown {
                    keycode: Some(K::Return),
                    ..
                } if p.ui.menu == Some(Menu::Playlist) => {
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
                Event::TextInput { text, .. } if p.ui.menu == Some(Menu::Network) => {
                    if p.ui.url.len() + text.len() <= 8192 {
                        p.ui.url.push_str(&text)
                    }
                    continue;
                }
                Event::KeyDown {
                    keycode: Some(k),
                    keymod,
                    ..
                } if p.ui.menu == Some(Menu::Network) => {
                    let ctrl = keymod
                        .intersects(sdl2::keyboard::Mod::LCTRLMOD | sdl2::keyboard::Mod::RCTRLMOD);
                    match k {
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
                            continue;
                        }
                        K::V if ctrl => {
                            if let Some(text) = copied()? {
                                p.ui.url = text
                            }
                            continue;
                        }
                        _ => continue,
                    }
                }
                Event::TextInput { text, .. }
                    if matches!(p.ui.menu, Some(Menu::Name | Menu::Search | Menu::Bookmark)) =>
                {
                    p.ui.lib.edit(&text, p.ui.menu.unwrap());
                    p.ui.offset = 0;
                    continue;
                }
                Event::KeyDown {
                    keycode: Some(k), ..
                } if matches!(p.ui.menu, Some(Menu::Name | Menu::Search | Menu::Bookmark)) => {
                    let menu = p.ui.menu.unwrap();
                    match k {
                        K::Backspace => {
                            p.ui.lib.edit("", menu);
                            p.ui.offset = 0;
                            continue;
                        }
                        K::Escape => {
                            if menu == Menu::Search {
                                p.ui.lib.query.clear()
                            }
                            Action::Hide
                        }
                        K::Return if menu == Menu::Search => Action::Hide,
                        K::Return => Action::Store(menu == Menu::Bookmark),
                        _ => continue,
                    }
                }
                Event::TextInput { text, .. } if typing => {
                    if p.ui.sub.query.len() < 160 {
                        p.ui.sub.query.push_str(&text);
                        p.ui.page = 0;
                    }
                    continue;
                }
                Event::KeyDown {
                    keycode: Some(k), ..
                } if typing && k != K::Escape => {
                    if k == K::Backspace {
                        p.ui.sub.query.pop();
                        p.ui.page = 0;
                    }
                    if k == K::Return {
                        p.ui.buttons
                            .iter()
                            .find_map(|(_, a)| {
                                matches!(a, Action::Jump(_) | Action::Sync(_)).then_some(*a)
                            })
                            .unwrap_or(Action::Hide)
                    } else {
                        continue;
                    }
                }
                Event::RenderTargetsReset { .. } | Event::RenderDeviceReset { .. } => {
                    surface = view::Surface::new(&creator);
                    continue;
                }
                Event::Quit { .. } => {
                    p.remember();
                    return Ok(());
                }
                Event::AudioDeviceAdded { iscapture, .. } => {
                    if !iscapture {
                        outputs_changed = true;
                        p.revive()
                    }
                    continue;
                }
                Event::AudioDeviceRemoved {
                    iscapture: false, ..
                } => {
                    outputs_changed = true;
                    continue;
                }
                Event::DropFile { filename, .. } => {
                    p.ingest(vec![filename.into()], false);
                    continue;
                }
                Event::KeyDown {
                    keycode: Some(k),
                    keymod,
                    ..
                } if !keymod
                    .intersects(sdl2::keyboard::Mod::LCTRLMOD | sdl2::keyboard::Mod::RCTRLMOD)
                    && p.dial_key(
                        k,
                        keymod.intersects(
                            sdl2::keyboard::Mod::LSHIFTMOD | sdl2::keyboard::Mod::RSHIFTMOD,
                        ),
                    ) =>
                {
                    continue;
                }
                Event::KeyDown {
                    keycode: Some(k),
                    keymod,
                    ..
                } => {
                    use sdl2::keyboard::Mod;
                    let ctrl = keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
                    // Together they are AltGr, which types letters.
                    let only = ctrl && !keymod.intersects(Mod::LALTMOD | Mod::RALTMOD);
                    if let Some(binding) = p.ui.bindings.lookup(k, ctrl) {
                        binding
                    } else {
                        match k {
                            K::Escape if p.ui.pip.is_some() => Action::Key(K::Y),
                            K::Escape if p.ui.menu.is_some() => Action::Hide,
                            K::Escape if c.window().fullscreen_state() != FullscreenType::Off => {
                                Action::Key(K::F)
                            }
                            K::Escape => {
                                p.remember();
                                return Ok(());
                            }
                            K::Q if only => {
                                p.remember();
                                return Ok(());
                            }
                            K::V if only => {
                                if let Some(text) = copied()?.filter(|v| v.contains("://")) {
                                    p.ui.url = text
                                }
                                Action::Menu(Menu::Network)
                            }
                            _ => p.shortcut(k, keymod),
                        }
                    }
                }
                Event::MouseWheel { y, .. }
                    if y != 0
                        && matches!(p.hit(p.ui.mouse.0, p.ui.mouse.1), Some(Action::Volume)) =>
                {
                    Action::Key(if y > 0 { K::Up } else { K::Down })
                }
                Event::MouseWheel { y, .. }
                    if p.ui.menu.is_none() && p.ui.bindings.wheel(y).is_some() =>
                {
                    p.ui.bindings.wheel(y).unwrap()
                }
                Event::MouseWheel { y, .. } if y != 0 && p.on_film(p.ui.mouse.0, p.ui.mouse.1) => {
                    Action::Key(if y > 0 { K::Up } else { K::Down })
                }
                Event::MouseWheel { y, .. } if p.ui.menu.is_some() && p.roll(y) => continue,
                Event::MouseWheel { y, .. } => {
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
                    continue;
                }
                Event::MouseMotion {
                    x, y, mousestate, ..
                } => {
                    p.ui.mouse = (x, y);
                    if mousestate.left() {
                        p.slide(x)
                    } else {
                        p.let_go();
                        if let Some(menu) = p.next_title(x, y)
                            && let Err(e) = p.action(Action::Menu(menu), &mut c)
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
                    continue;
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
                        continue;
                    }
                    Some(Action::Slide(dial)) => {
                        p.grab(dial, (x, y), clicks % 2 == 0);
                        continue;
                    }
                    Some(Action::Track(i)) => {
                        p.ui.drag = Some(i);
                        p.ui.hover = Some(i);
                        continue;
                    }
                    Some(Action::Volume) => {
                        let area = p.ui.buttons.iter().find(|b| matches!(b.1, Action::Volume));
                        p.ui.dial = area.map(|(r, _)| (r.x() + 4, r.width() as i32 - 8));
                        p.slide(x);
                        continue;
                    }
                    Some(Action::Seek) => {
                        p.ui.scrub = true;
                        p.scrub(x);
                        continue;
                    }
                    Some(a) => a,
                    None => Action::Hide,
                },
                Event::Window {
                    win_event: sdl2::event::WindowEvent::FocusLost,
                    ..
                } => {
                    p.let_go();
                    continue;
                }
                Event::MouseButtonUp { x, y, .. } => {
                    let drag = p.ui.drag;
                    p.let_go();
                    if let Some(i) = drag
                        && let Some(Action::Track(j)) = p.hit(x, y)
                    {
                        if i != j {
                            p.reorder(i, j);
                            continue;
                        }
                        Action::Track(i)
                    } else {
                        continue;
                    }
                }
                _ => continue,
            };
            if let Err(e) = p.action(action, &mut c) {
                p.msg = e
            }
            if matches!(action, Action::Key(K::Up | K::Down | K::M)) {
                p.watch_volume(true);
                if before.1 {
                    // The volume shows by itself, without all of the controls.
                    (activity, p.ui.hidden) = before
                }
            }
            if matches!(
                action,
                Action::Dialog(_) | Action::Recent(_) | Action::Audio(_) | Action::Track(_)
            ) {
                last = Instant::now();
                activity = last
            }
        }
        if outputs_changed && p.ui.menu == Some(Menu::Devices) {
            p.refresh_devices();
        }
        p.watch_volume(false);
        let now = Instant::now();
        p.ui.hidden = p.ui.pip.is_some()
            || p.ui.full
                && p.playing
                && p.ui.over.is_none()
                && activity.elapsed() > Duration::from_secs(3)
                && p.ui.menu.is_none()
                && p.ui.drag.is_none()
                && !p.ui.scrub;
        ctx.mouse().show_cursor(!p.ui.hidden || p.ui.pip.is_some());
        p.go_on((now - last).as_secs_f64().min(0.1));
        if checkpoint.elapsed() > Duration::from_secs(15) && p.playing {
            p.checkpoint();
            checkpoint = now
        }
        last = now;

        if !p.ui.behind {
            pace(cycle)
        }
    }
}
