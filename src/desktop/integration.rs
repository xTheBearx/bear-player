use super::*;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
pub(super) enum Command {
    Raise,
    ToggleWindow,
    Quit,
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Stop,
    Jump(f64),
    Position(String, f64),
    Volume(f32),
    Speed(f64),
    Shuffle(bool),
    Repeat(bool, bool),
    Open(String),
}
#[derive(Clone, Default, PartialEq)]
struct State {
    title: String,
    track: String,
    length: i64,
    position: i64,
    playing: bool,
    loaded: bool,
    seek: bool,
    next: bool,
    volume: f64,
    speed: f64,
    shuffle: bool,
    repeat: &'static str,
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
            .filter(|m| !m.live)
            .map_or(0, |m| (m.duration() * 1e6) as i64),
        position: (p.pos * 1e6) as i64,
        playing: p.playing,
        loaded: m.is_some(),
        seek: m.is_some_and(|m| !m.live),
        next: p.list.len() > 1,
        volume: p.volume as f64,
        speed: p.speed,
        shuffle: p.ui.shuffle,
        repeat: if p.repeat {
            "Track"
        } else if p.ui.repeat_all {
            "Playlist"
        } else {
            "None"
        },
    }
}
pub(super) struct Controls {
    #[cfg(any(windows, target_os = "linux"))]
    native: Option<platform::Native>,
    private: bool,
}
impl Controls {
    pub fn start(private: bool) -> Self {
        Self {
            private,
            #[cfg(any(windows, target_os = "linux"))]
            native: platform::Native::new(),
        }
    }
    pub fn tick(&mut self, p: &mut Player, c: &mut WindowCanvas) -> bool {
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(native) = self.native.as_mut() {
            let state = snapshot(p, self.private);
            #[cfg(windows)]
            native.background_keys(state.loaded && !c.window().has_input_focus());
            for cmd in native.tick(&state) {
                match cmd {
                    Command::Quit => {
                        p.remember();
                        return false;
                    }
                    Command::Raise => {
                        c.window_mut().show();
                        c.window_mut().restore();
                        c.window_mut().raise()
                    }
                    Command::ToggleWindow => {
                        if c.window().is_minimized() || c.window().window_flags() & 8 != 0 {
                            c.window_mut().show();
                            c.window_mut().restore();
                            c.window_mut().raise()
                        } else {
                            c.window_mut().minimize()
                        }
                    }
                    Command::Toggle => p.key(K::Space),
                    Command::Play if !p.playing => p.key(K::Space),
                    Command::Pause if p.playing => p.key(K::Space),
                    Command::Stop => p.key(K::S),
                    Command::Previous => p.key(K::P),
                    Command::Next => p.key(K::N),
                    Command::Jump(delta) if state.seek => p.seek(p.pos + delta),
                    Command::Position(id, t) if id == state.track && state.seek => p.seek(t),
                    Command::Volume(v) if v.is_finite() => p.volume = v.clamp(0., 1.),
                    Command::Speed(v) if v.is_finite() => {
                        p.speed = v.clamp(0.5, 2.);
                        p.seek(p.pos)
                    }
                    Command::Shuffle(value) => {
                        p.ui.shuffle = value;
                        p.reset_order()
                    }
                    Command::Repeat(one, all) => {
                        p.repeat = one;
                        p.ui.repeat_all = all
                    }
                    Command::Open(url) => {
                        if bear_player::network::remote(std::path::Path::new(&url)) {
                            p.ingest(vec![url.into()], true)
                        } else if let Some(path) = file_uri(&url) {
                            p.ingest(vec![path.into()], true)
                        }
                    }
                    _ => (),
                }
            }
        }
        true
    }
}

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
