//! Keep startup, display changes and event pacing on the SDL thread.

use super::*;
use sdl2::event::WindowEvent as W;
use sdl2::keyboard::TextInputUtil as Text;

pub(super) fn startup(p: &mut Player) -> bool {
    let private = std::env::args_os().any(|s| s == "--private");
    let portable = std::env::args_os().any(|s| s == "--portable");
    if !private {
        configure(p, portable);
    }
    let flags = ["--private", "--portable", "--scan", "--compatibility"];
    let args = std::env::args_os()
        .skip(1)
        .filter(|s| !flags.iter().any(|flag| s == *flag))
        // Those of a test are not for the player.
        .filter(|_| !cfg!(test))
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    p.load_preferences();
    p.session_start(!args.is_empty());
    let dir = p.ui.history.file.as_ref().and_then(|v| v.parent());
    p.ui.health.observe(dir.map(PathBuf::from));
    if !args.is_empty() {
        p.ingest(args, true)
    }

    private
}

fn configure(p: &mut Player, portable: bool) {
    let old;
    (p.ui.history, old) = History::read(portable);
    // The default device stays if it does not take that many.
    let channels = p.ui.history.channels;
    if channels != p.audio.wanted() {
        let _ = p.audio.switch(None, channels);
    }
    if let Some(error) = p.ui.history.problem.take() {
        p.msg = error;
    } else if old {
        p.msg = "To keep recently played files, enable Recent".into();
        p.store()
    }
    if let Some(dir) = p.ui.history.file.as_ref().and_then(|p| p.parent()) {
        let _ = bear_player::set_index_directory(dir.join("indexes"));
        match files::optional(&dir.join("bindings.txt"), 64 << 10) {
            Ok(Some(text)) => match bindings::Bindings::parse(&text) {
                Ok(keys) => p.ui.bindings = keys,
                Err(e) => p.msg = e,
            },
            Ok(None) => (),
            Err(e) => p.msg = format!("Repair bindings.txt and restart · {e}"),
        }
    }
}

pub(super) fn observe(p: &mut Player, event: &Event) {
    look::pointer(event);
    p.ui.tooltip.observe(event);
    let action = match event {
        Event::Window {
            win_event: W::FocusLost,
            ..
        } => "focus lost",
        Event::Window {
            win_event: W::FocusGained,
            ..
        } => "focus gained",
        Event::KeyDown { .. } => "key",
        Event::MouseButtonDown { .. } => "click",
        _ => return,
    };
    p.ui.health.action(action);
}

fn display(event: &Event) -> bool {
    matches!(
        event,
        Event::Window {
            win_event: W::DisplayChanged(_) | W::Restored,
            ..
        } | Event::Display { .. }
            | Event::RenderTargetsReset { .. }
            | Event::RenderDeviceReset { .. }
    )
}

pub(super) fn mode(p: &mut Player, c: &WindowCanvas, input: &Text) -> bool {
    let typing = typing(p.ui.menu)
        || matches!(
            p.ui.menu,
            Some(Menu::Guide | Menu::Preferences(_) | Menu::Style)
        );
    if typing && !input.is_active() {
        input.start()
    } else if !typing && input.is_active() {
        input.stop()
    }
    let state = c.window().fullscreen_state();
    let full = p.ui.pip.is_none() && state != FullscreenType::Off;
    if full != p.ui.full {
        p.ui.full = full;
        p.ui.over = None
    }
    typing
}

pub(super) fn finish_cycle(p: &Player, cycle: Instant) {
    let waiting = p
        .media
        .as_ref()
        .is_some_and(|m| m.source.video && m.waiting && m.output.shown.is_none());
    if p.loader.busy() || waiting {
        let interval = Duration::from_millis(4);
        std::thread::sleep(interval.saturating_sub(cycle.elapsed()))
    } else if !p.ui.behind {
        pace(cycle)
    }
}

type Notice = Option<Outcome>;

pub(super) fn notify(p: &mut Player, e: &Event, last: &mut Instant) -> Notice {
    match e {
        Event::AppDidEnterForeground { .. } => {
            p.revive();
            p.seek_quietly();
            *last = Instant::now();
            Some(Outcome::Redraw)
        }
        Event::AudioDeviceAdded {
            iscapture: false, ..
        } => {
            p.revive();
            Some(Outcome::OutputsChanged)
        }
        Event::AudioDeviceRemoved {
            iscapture: false, ..
        } => Some(Outcome::OutputsChanged),
        _ if display(e) => Some(Outcome::Redraw),
        _ => None,
    }
}
