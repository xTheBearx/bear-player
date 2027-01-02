//! Dispatch desktop media commands and publish playback state.

use super::*;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
#[allow(
    unsafe_code,
    reason = "the tray icon and media keys of Windows go through C functions"
)]
mod platform;
mod protocol;
pub(super) use protocol::Command;
use protocol::State;

#[cfg(any(test, target_os = "linux"))]
fn accepts_position(track: &str, current: usize, time: f64, duration: f64) -> bool {
    time >= 0. && time <= duration && track == format!("/org/mpris/MediaPlayer2/track/{current}")
}
fn seekable(p: &Player) -> Option<&Playback> {
    p.media
        .as_ref()
        .filter(|m| !m.source.live && !m.source.still)
}
#[cfg(any(test, target_os = "linux"))]
fn set_position(p: &mut Player, id: &str, time: f64) {
    if let Some(media) = seekable(p)
        && accepts_position(id, p.idx, time, media.duration())
    {
        p.seek(time)
    }
}
#[cfg(any(test, target_os = "linux"))]
fn set_speed(p: &mut Player, speed: f64) {
    if speed.is_finite() && !p.is_still() {
        p.speed = speed.clamp(0.5, 2.);
        p.seek(p.pos)
    }
}
fn repeat_mode(p: &Player) -> &'static str {
    if p.repeat {
        "Track"
    } else if p.ui.repeat_all {
        "Playlist"
    } else {
        "None"
    }
}
fn snapshot(p: &Player, private: bool) -> State {
    let m = p.media.as_ref();
    State {
        title: if private {
            "Bear Player".to_owned()
        } else {
            p.list.get(p.idx).map_or(String::new(), |p| filename(p))
        },
        track: format!("/org/mpris/MediaPlayer2/track/{}", p.idx),
        length: m
            .filter(|m| !m.source.live)
            .map_or(0, |m| (m.duration() * 1e6) as i64),
        position: (p.pos * 1e6) as i64,
        playing: p.playing,
        stopped: p.stopped,
        can_play: m.is_some() || p.loader.busy() || (p.stopped && !p.list.is_empty()),
        loaded: m.is_some(),
        seek: seekable(p).is_some(),
        next: p.list.len() > 1,
        volume: p.volume as f64,
        speed: p.playback_rate(),
        shuffle: p.ui.shuffle,
        repeat: repeat_mode(p),
    }
}
pub(super) struct Controls {
    #[cfg(any(windows, target_os = "linux"))]
    native: Option<platform::Native>,
    private: bool,
}
impl Controls {
    pub fn start(private: bool) -> Self {
        #[cfg(windows)]
        platform::full_speed();
        Self {
            private,
            #[cfg(any(windows, target_os = "linux"))]
            native: platform::Native::new(),
        }
    }
    pub fn tick(&mut self, p: &mut Player, c: &mut WindowCanvas) -> bool {
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(native) = self.native.as_mut() {
            return dispatch(native.commands(), p, c);
        }
        true
    }

    // Commands, completed jobs and accessibility actions can all change
    // playback. Publish their final state before the next blocking wait.
    pub fn publish(&mut self, p: &Player, c: &WindowCanvas) {
        #[cfg(not(windows))]
        let _ = c;
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(native) = self.native.as_mut() {
            let state = snapshot(p, self.private);
            #[cfg(windows)]
            native.background_keys(state.can_play && !c.window().has_input_focus());
            #[cfg(target_os = "linux")]
            native.publish(&state);
        }
    }

    pub fn deadline(&self) -> Option<Duration> {
        #[cfg(windows)]
        if let Some(native) = &self.native {
            return native.deadline();
        }
        None
    }
}

fn toggle_window(c: &mut WindowCanvas) {
    if c.window().is_minimized() || c.window().window_flags() & 8 != 0 {
        c.window_mut().show();
        c.window_mut().restore();
        c.window_mut().raise()
    } else {
        c.window_mut().minimize()
    }
}

#[cfg(target_os = "linux")]
fn open(p: &mut Player, url: String) {
    if bear_player::network::remote(std::path::Path::new(&url)) {
        p.ingest(vec![url.into()], true)
    } else if let Some(path) = file_uri(&url) {
        p.ingest(vec![path], true)
    }
}
fn dispatch(
    commands: impl IntoIterator<Item = Command>,
    p: &mut Player,
    c: &mut WindowCanvas,
) -> bool {
    commands.into_iter().all(|cmd| dispatch_one(cmd, p, c))
}

fn dispatch_one(cmd: Command, p: &mut Player, c: &mut WindowCanvas) -> bool {
    match cmd {
        #[cfg(any(windows, test))]
        Command::Appearance => p.ui.refresh_appearance(),
        Command::Quit => {
            p.remember();
            return false;
        }
        Command::Raise => {
            c.window_mut().show();
            c.window_mut().restore();
            c.window_mut().raise()
        }
        Command::ToggleWindow => toggle_window(c),
        Command::Toggle => p.key(K::Space),
        Command::Stop => p.key(K::S),
        Command::Previous => p.key(K::P),
        Command::Next => p.key(K::N),
        #[cfg(any(test, target_os = "linux"))]
        other => extended_command(p, other),
    }
    true
}

#[cfg(any(test, target_os = "linux"))]
fn extended_command(p: &mut Player, cmd: Command) {
    match cmd {
        Command::Play if !p.playing => p.key(K::Space),
        Command::Pause if p.playing => p.key(K::Space),
        // Earlier commands in this batch can switch tracks.
        Command::Jump(dt) if seekable(p).is_some() => p.seek(p.pos + dt),
        Command::Position(id, t) => set_position(p, &id, t),
        Command::Speed(v) => set_speed(p, v),
        #[cfg(target_os = "linux")]
        other => linux_command(p, other),
        #[cfg(not(target_os = "linux"))]
        _ => (),
    }
}

#[cfg(target_os = "linux")]
fn linux_command(p: &mut Player, cmd: Command) {
    match cmd {
        Command::AdjustVolume(step) => p.volume = (p.volume + step).clamp(0., LOUDEST),
        Command::Volume(v) if v.is_finite() => p.volume = v.clamp(0., LOUDEST),
        Command::Shuffle(value) => {
            p.ui.shuffle = value;
            p.reset_order()
        }
        Command::Repeat(one, all) => {
            p.repeat = one;
            p.ui.repeat_all = all
        }
        Command::Open(url) => open(p, url),
        _ => (),
    }
}

#[cfg(any(test, target_os = "linux"))]
fn file_uri(url: &str) -> Option<PathBuf> {
    let path = url.strip_prefix("file://")?;
    let path = path
        .strip_prefix("localhost/")
        .map(|s| format!("/{s}"))
        .unwrap_or_else(|| path.to_owned());
    if !path.starts_with('/') || path.contains(['?', '#']) {
        return None;
    }
    let mut bytes = path.bytes();
    let mut data = Vec::new();
    while let Some(v) = bytes.next() {
        let v = if v == b'%' {
            let hi = (bytes.next()? as char).to_digit(16)?;
            let lo = (bytes.next()? as char).to_digit(16)?;
            (16 * hi + lo) as u8
        } else {
            v
        };
        if v == 0 {
            return None;
        }
        data.push(v);
    }
    Some(PathBuf::from(String::from_utf8(data).ok()?))
}
#[test]
fn uris() {
    assert_eq!(
        file_uri("file:///tmp/movie%20clip.mp4").unwrap(),
        PathBuf::from("/tmp/movie clip.mp4")
    );
    assert!(file_uri("file://example.com/foo").is_none());
}

#[test]
fn positions_require_the_current_track_and_a_valid_time() {
    let track = "/org/mpris/MediaPlayer2/track/7";
    assert!(accepts_position(track, 7, 0., 20.));
    assert!(accepts_position(track, 7, 20., 20.));
    assert!(!accepts_position(track, 8, 1., 20.));
    assert!(!accepts_position(track, 7, -1., 20.));
    assert!(!accepts_position(track, 7, 21., 20.));
}

#[cfg(test)]
pub(super) fn exercise_slide(p: &mut Player, c: &mut WindowCanvas) {
    let state = snapshot(p, true);
    assert!(!state.seek);
    assert_eq!(state.speed, 1.);
    let before = (p.pos, p.speed);
    let commands = [
        Command::Position(state.track, 1.),
        Command::Jump(1.),
        Command::Speed(0.5),
    ];
    assert!(dispatch(commands, p, c));
    assert_eq!((p.pos, p.speed), before);
}

#[cfg(test)]
fn press(p: &mut Player, c: &mut WindowCanvas, key: K, repeat: bool) -> bool {
    p.media_key(
        &Event::KeyDown {
            timestamp: 0,
            window_id: c.window().id(),
            keycode: Some(key),
            scancode: None,
            keymod: sdl2::keyboard::Mod::NOMOD,
            repeat,
        },
        c,
    )
    .unwrap()
}

#[cfg(test)]
fn exercise_media_keys(p: &mut Player, c: &mut WindowCanvas) {
    p.ui.menu = Some(Menu::Network);
    assert!(!press(p, c, K::S, false));
    assert!(press(p, c, K::AudioPlay, false));
    assert!(press(p, c, K::AudioPlay, true));
    assert!(!p.playing && !snapshot(p, true).stopped);
    assert!(p.ui.menu == Some(Menu::Network));
    p.ui.menu = None;
    let old = std::mem::replace(
        &mut p.ui.bindings,
        bindings::Bindings::parse(&format!("{}=disabled", K::AudioPlay.name())).unwrap(),
    );
    assert!(press(p, c, K::AudioPlay, false));
    assert!(!p.playing);
    p.ui.bindings = old;
    assert!(press(p, c, K::AudioNext, false));
    assert!(press(p, c, K::AudioNext, true));
    assert_eq!(p.idx, 1);
}

#[cfg(test)]
pub(super) fn exercise_transport(p: &mut Player, c: &mut WindowCanvas) {
    let (wake, rx) = std::sync::mpsc::sync_channel(1);
    let saved = p.ui.appearance.replace(wake);
    assert!(dispatch([Command::Appearance, Command::Appearance], p, c));
    assert_eq!(rx.try_iter().count(), 1);
    p.ui.appearance = saved;
    exercise_media_keys(p, c);
    // A stop while opening must not be undone by a late worker completion.
    assert!(press(p, c, K::AudioStop, false));
    p.poll_open();
    assert!(p.stopped && !p.playing && !p.loader.busy());
    assert!(snapshot(p, true).can_play);
    assert!(dispatch([Command::Play], p, c));
    p.wait_ready();
    assert!(p.playing && !p.stopped);
    assert!(press(p, c, K::AudioPrev, false));
    p.wait_ready();
    assert_eq!(p.idx, 0);
    exercise_playback(p, c);
}

#[cfg(test)]
fn exercise_playback(p: &mut Player, c: &mut WindowCanvas) {
    assert!(dispatch(
        [Command::Pause, Command::Jump(3.), Command::Pause],
        p,
        c
    ));
    assert_eq!(p.pos, 3.);
    assert!(!p.playing && !p.stopped);
    assert!(dispatch([Command::Stop, Command::Stop], p, c));
    let state = snapshot(p, true);
    assert!(state.stopped && !state.playing && state.loaded);
    assert_eq!(state.position, 0);
    assert!(dispatch([Command::Play, Command::Play], p, c));
    p.wait_ready();
    assert!(p.playing && !p.stopped);
    // Exercise the no-rewind path without needing a network stream.
    p.media.as_mut().unwrap().source.live = true;
    p.audio.queue_audio(&[0.; 128]).unwrap();
    assert!(dispatch([Command::Stop], p, c));
    assert!(p.media.is_none() && snapshot(p, true).can_play);
    assert_eq!(p.queued(), 0);
    assert!(dispatch([Command::Toggle], p, c));
    p.wait_ready();
    assert!(p.playing && !p.stopped);
}
