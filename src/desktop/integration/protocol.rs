//! Media commands and playback state exchanged with the desktop.
pub(in crate::desktop) enum Command {
    #[cfg(any(windows, test))]
    Appearance,
    Raise,
    ToggleWindow,
    Quit,
    #[cfg(any(test, target_os = "linux"))]
    Play,
    #[cfg(any(test, target_os = "linux"))]
    Pause,
    Toggle,
    Next,
    Previous,
    Stop,
    #[cfg(any(test, target_os = "linux"))]
    Jump(f64),
    #[cfg(any(test, target_os = "linux"))]
    Position(String, f64),
    #[cfg(target_os = "linux")]
    Volume(f32),
    #[cfg(target_os = "linux")]
    AdjustVolume(f32),
    #[cfg(any(test, target_os = "linux"))]
    Speed(f64),
    #[cfg(target_os = "linux")]
    Shuffle(bool),
    #[cfg(target_os = "linux")]
    Repeat(bool, bool),
    #[cfg(target_os = "linux")]
    Open(String),
}
#[derive(Clone, Default, PartialEq)]
pub(super) struct State {
    pub(super) title: String,
    pub(super) track: String,
    pub(super) length: i64,
    pub(super) position: i64,
    pub(super) playing: bool,
    pub(super) stopped: bool,
    pub(super) can_play: bool,
    pub(super) loaded: bool,
    pub(super) seek: bool,
    pub(super) next: bool,
    pub(super) volume: f64,
    pub(super) speed: f64,
    pub(super) shuffle: bool,
    pub(super) repeat: &'static str,
}
