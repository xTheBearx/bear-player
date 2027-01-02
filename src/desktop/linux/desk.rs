//! Share playback state and queued commands between the SDL and D-Bus threads.

use super::super::protocol::{Command, State};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::Waker,
};
use zbus::{ObjectPath, Variant};

#[derive(Default)]
pub(super) struct Desk {
    pub(super) state: State,
    pub(super) commands: Vec<Command>,
    /// What others have to be told: a jump to a place, and other changes.
    pub(super) seeked: Option<i64>,
    pub(super) changed: Option<State>,
    /// The player ends, or the bus is gone.
    pub(super) over: bool,
    pub(super) waker: Option<Waker>,
}
#[derive(Clone, Default)]
pub(super) struct Shared(Arc<Mutex<Desk>>);
impl Shared {
    pub(super) fn desk(&self) -> MutexGuard<'_, Desk> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub(super) fn send(&self, command: Command) {
        self.set(command, |_| {})
    }
    /// Shows a new value at once, although the window has yet to take it over.
    pub(super) fn set(&self, command: Command, change: impl FnOnce(&mut State)) {
        let mut desk = self.desk();
        change(&mut desk.state);
        desk.commands.push(command);
        drop(desk);
        crate::wake::changed();
    }
    pub(super) fn get<T>(&self, value: impl FnOnce(&State) -> T) -> T {
        value(&self.desk().state)
    }
}
pub(super) fn status(s: &State) -> &'static str {
    match (s.loaded && !s.stopped, s.playing) {
        (false, _) => "Stopped",
        (_, true) => "Playing",
        _ => "Paused",
    }
}
pub(super) fn metadata(s: &State) -> BTreeMap<&'static str, Variant<'static>> {
    let track = ObjectPath::try_from(s.track.clone());
    match track {
        Ok(track) if s.loaded => BTreeMap::from([
            ("mpris:trackid", Variant::from(track)),
            ("mpris:length", Variant::from(s.length)),
            ("xesam:title", Variant::from(s.title.clone())),
        ]),
        _ => BTreeMap::new(),
    }
}
/// All that can change, for those who listen.
pub(super) fn changes(s: &State) -> BTreeMap<&'static str, Variant<'static>> {
    let pause = s.loaded && !s.stopped;
    BTreeMap::from([
        ("PlaybackStatus", Variant::from(status(s))),
        ("Metadata", Variant::from(metadata(s))),
        ("Volume", Variant::from(s.volume)),
        ("Rate", Variant::from(s.speed)),
        ("LoopStatus", Variant::from(s.repeat)),
        ("Shuffle", Variant::from(s.shuffle)),
        ("CanSeek", Variant::from(s.seek)),
        ("CanPlay", Variant::from(s.can_play)),
        ("CanPause", Variant::from(pause)),
        ("CanGoNext", Variant::from(s.next)),
        ("CanGoPrevious", Variant::from(s.next)),
    ])
}
