// Media keys, the controls of the desktop (MPRIS) and the tray icon, all over
// D-Bus. A thread of its own talks to the bus, so that the window never waits
// for it. Both sides meet in `Desk`: the window leaves what it plays there and
// takes the commands of others.
use super::{Command, State};
use std::{
    collections::BTreeMap,
    future::poll_fn,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    task::{Poll, Waker},
    time::Duration,
};
use zbus::{
    Connection, MatchRule, MessageStream, ObjectPath, Variant,
    connection::Builder,
    export::futures_core::Stream,
    fdo::{Error, RequestNameFlags},
    interface,
    message::{Flags, Message, Type},
};
const NAME: &str = "org.mpris.MediaPlayer2.bearplayer";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PATH: &str = "/org/mpris/MediaPlayer2";
const ITEM: &str = "/StatusNotifierItem";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const BUS: &str = "org.freedesktop.DBus";
#[derive(Default)]
struct Desk {
    state: State,
    commands: Vec<Command>,
    /// What others have to be told: a jump to a place, and other changes.
    seeked: Option<i64>,
    changed: Option<State>,
    /// The player ends, or the bus is gone.
    over: bool,
    waker: Option<Waker>,
}
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Desk>>);
impl Shared {
    fn desk(&self) -> MutexGuard<'_, Desk> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn send(&self, command: Command) {
        self.desk().commands.push(command)
    }
    /// Shows a new value at once, although the window has yet to take it over.
    fn set(&self, command: Command, change: impl FnOnce(&mut State)) {
        let mut desk = self.desk();
        change(&mut desk.state);
        desk.commands.push(command)
    }
    fn get<T>(&self, value: impl FnOnce(&State) -> T) -> T {
        value(&self.desk().state)
    }
}
fn status(s: &State) -> &'static str {
    match (s.loaded && !s.stopped, s.playing) {
        (false, _) => "Stopped",
        (_, true) => "Playing",
        _ => "Paused",
    }
}
fn metadata(s: &State) -> BTreeMap<&'static str, Variant<'static>> {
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
/// A number that the player can use.
fn finite(v: f64) -> Result<f64, Error> {
    let error = || Error::InvalidArgs("Not a number".into());
    v.is_finite().then_some(v).ok_or_else(error)
}

struct Root(Shared);
#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        self.0.send(Command::Raise)
    }
    fn quit(&self) {
        self.0.send(Command::Quit)
    }
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> &str {
        "Bear Player"
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        "bear-player"
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<&str> {
        vec!["file", "http", "https", "rtsp", "rtp"]
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<&str> {
        vec![
            "audio/mpeg",
            "video/mp4",
            "audio/ogg",
            "video/x-matroska",
            "audio/flac",
        ]
    }
}

struct Transport(Shared);
#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Transport {
    fn next(&self) {
        self.0.send(Command::Next)
    }
    fn previous(&self) {
        self.0.send(Command::Previous)
    }
    fn pause(&self) {
        self.0.send(Command::Pause)
    }
    fn play_pause(&self) {
        self.0.send(Command::Toggle)
    }
    fn stop(&self) {
        self.0.send(Command::Stop)
    }
    fn play(&self) {
        self.0.send(Command::Play)
    }
    fn seek(&self, offset: i64) {
        self.0.send(Command::Jump(offset as f64 / 1e6))
    }
    fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
        let time = position as f64 / 1e6;
        self.0.send(Command::Position(track_id.to_string(), time))
    }
    fn open_uri(&self, uri: String) {
        self.0.send(Command::Open(uri))
    }
    #[zbus(property)]
    fn playback_status(&self) -> &str {
        self.0.get(status)
    }
    #[zbus(property)]
    fn metadata(&self) -> BTreeMap<&str, Variant<'_>> {
        self.0.get(metadata)
    }
    #[zbus(property)]
    fn loop_status(&self) -> &str {
        self.0.get(|s| s.repeat)
    }
    #[zbus(property)]
    fn set_loop_status(&self, value: String) {
        let repeat = match value.as_str() {
            "Track" => "Track",
            "Playlist" => "Playlist",
            _ => "None",
        };
        let command = Command::Repeat(repeat == "Track", repeat == "Playlist");
        self.0.set(command, |s| s.repeat = repeat)
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        self.0.get(|s| s.speed)
    }
    #[zbus(property)]
    fn set_rate(&self, value: f64) -> Result<(), Error> {
        let value = finite(value)?.clamp(0.5, 2.);
        self.0.set(Command::Speed(value), |s| s.speed = value);
        Ok(())
    }
    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.0.get(|s| s.shuffle)
    }
    #[zbus(property)]
    fn set_shuffle(&self, value: bool) {
        self.0.set(Command::Shuffle(value), |s| s.shuffle = value)
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.0.get(|s| s.volume)
    }
    #[zbus(property)]
    fn set_volume(&self, value: f64) -> Result<(), Error> {
        let value = finite(value)?.clamp(0., crate::LOUDEST as f64) as f32;
        let command = Command::Volume(value);
        self.0.set(command, |s| s.volume = value as f64);
        Ok(())
    }
    /// It changes all the time, so others hear of jumps only.
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        self.0.get(|s| s.position)
    }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        0.5
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        2.
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.0.get(|s| s.next)
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.0.get(|s| s.next)
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.0.get(|s| s.can_play)
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.0.get(|s| s.loaded && !s.stopped)
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.0.get(|s| s.seek)
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
    #[zbus(signal)]
    async fn seeked(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        position: i64,
    ) -> zbus::Result<()>;
}
/// All that can change, for those who listen.
fn changes(s: &State) -> BTreeMap<&'static str, Variant<'static>> {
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

struct Tray(Shared);
#[interface(name = "org.kde.StatusNotifierItem")]
impl Tray {
    fn activate(&self, _x: i32, _y: i32) {
        self.0.send(Command::ToggleWindow)
    }
    fn secondary_activate(&self, _x: i32, _y: i32) {
        self.0.send(Command::Toggle)
    }
    fn context_menu(&self, _x: i32, _y: i32) {
        self.0.send(Command::Raise)
    }
    /// Several turns of the wheel can arrive before the window takes them, so
    /// each is a step from the volume of that time.
    fn scroll(&self, delta: i32, _orientation: String) {
        let step = delta.signum() as f32 * 0.05;
        self.0.send(Command::AdjustVolume(step))
    }
    #[zbus(property)]
    fn category(&self) -> &str {
        "ApplicationStatus"
    }
    #[zbus(property)]
    fn id(&self) -> &str {
        "bear-player"
    }
    #[zbus(property)]
    fn title(&self) -> &str {
        "Bear Player"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }
    /// The program may run without being installed, so that no icon has its
    /// name. An empty name asks for the picture.
    #[zbus(property)]
    fn icon_name(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        pictures()
    }
    #[zbus(property)]
    fn window_id(&self) -> u32 {
        0
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
}
/// The icon in two sizes as rows of alpha, red, green and blue.
fn pictures() -> Vec<(i32, i32, Vec<u8>)> {
    let Some((rgba, n)) = super::icon() else {
        return vec![];
    };
    let scaled = |size: usize| {
        let k = n / size;
        let mut bytes = Vec::with_capacity(4 * size * size);
        for i in 0..size * size {
            for c in [3, 0, 1, 2] {
                let at = |j| 4 * ((i / size * k + j / k) * n + i % size * k + j % k) + c;
                let sum: usize = (0..k * k).map(|j| rgba[at(j)] as usize).sum();
                bytes.push((sum / (k * k)) as u8)
            }
        }
        (size as i32, size as i32, bytes)
    };
    vec![scaled(32), scaled(64)]
}

/// What the thread of the bus wakes up for.
enum Task {
    Tell(Option<i64>, Option<State>),
    /// Another program shows the tray from now on, or none.
    Host(String),
    End,
}
async fn task(shared: &Shared, hosts: &mut MessageStream) -> Task {
    poll_fn(|context| {
        let mut desk = shared.desk();
        if desk.over {
            return Poll::Ready(Task::End);
        }
        if desk.seeked.is_some() || desk.changed.is_some() {
            return Poll::Ready(Task::Tell(desk.seeked.take(), desk.changed.take()));
        }
        desk.waker = Some(context.waker().clone());
        drop(desk);
        match Pin::new(&mut *hosts).poll_next(context) {
            Poll::Ready(Some(Ok(message))) => {
                let body = message.body();
                let names = body.deserialize::<(&str, &str, &str)>();
                Poll::Ready(Task::Host(names.map_or("", |n| n.2).into()))
            }
            Poll::Ready(Some(Err(_))) => Poll::Ready(Task::Host(String::new())),
            Poll::Ready(None) => Poll::Ready(Task::End),
            Poll::Pending => Poll::Pending,
        }
    })
    .await
}
/// The answer does not matter, and a tray that hangs must not stop this.
async fn register(bus: &Connection, host: &str) -> zbus::Result<()> {
    let call = Message::method_call("/StatusNotifierWatcher", "RegisterStatusNotifierItem")
        .destination(host)
        .interface(WATCHER)
        .with_flags(Flags::NO_REPLY_EXPECTED)
        .build(&ITEM)?;
    bus.send(&call).await
}
async fn serve(shared: &Shared) -> zbus::Result<()> {
    let bus = Builder::session()
        // In the order in which they were made.
        .serve_calls_sequentially(true)
        .serve_at(PATH, Root(shared.clone()))
        .serve_at(PATH, Transport(shared.clone()))
        .serve_at(ITEM, Tray(shared.clone()))
        .build()
        .await?;
    // A second player waits for the name until the first one ends.
    bus.request_name_with_flags(NAME, RequestNameFlags::empty())
        .await?;
    // The tray may start later than the player, or anew. Each one is told once.
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BUS)
        .interface(BUS)
        .member("NameOwnerChanged")
        .arg(0, WATCHER)
        .build()?;
    let mut hosts = MessageStream::for_match_rule(rule, &bus, None).await?;
    let reply = bus
        .call_method(
            Some(BUS),
            "/org/freedesktop/DBus",
            Some(BUS),
            "GetNameOwner",
            &WATCHER,
        )
        .await;
    let mut host = reply
        .ok()
        .and_then(|m| m.body().deserialize::<String>().ok())
        .unwrap_or_default();
    if !host.is_empty() {
        register(&bus, &host).await?
    }
    loop {
        match task(shared, &mut hosts).await {
            Task::Tell(seeked, changed) => {
                if let Some(position) = seeked {
                    let none = None::<&str>;
                    bus.emit_signal(none, PATH, PLAYER, "Seeked", &position)
                        .await?
                }
                if let Some(state) = changed {
                    let none = None::<&str>;
                    let body = (PLAYER, changes(&state), Vec::<&str>::new());
                    let properties = "org.freedesktop.DBus.Properties";
                    bus.emit_signal(none, PATH, properties, "PropertiesChanged", &body)
                        .await?
                }
            }
            Task::Host(new) => {
                if !new.is_empty() && new != host {
                    register(&bus, &new).await?
                }
                host = new
            }
            Task::End => break,
        }
    }
    drop(hosts);
    // After the answers that are still on their way.
    bus.graceful_shutdown().await;
    Ok(())
}
pub(super) struct Native {
    shared: Shared,
    old: State,
    ended: mpsc::Receiver<()>,
}
impl Native {
    pub(super) fn new() -> Option<Self> {
        std::env::var_os("DBUS_SESSION_BUS_ADDRESS")?;
        let shared = Shared::default();
        let (end, ended) = mpsc::channel();
        let desk = shared.clone();
        let work = move || {
            let _ = zbus::block_on(serve(&desk));
            desk.desk().over = true;
            let _ = end.send(());
        };
        let thread = std::thread::Builder::new().name("desktop bus".into());
        thread.spawn(work).ok()?;
        Some(Self {
            shared,
            old: State::default(),
            ended,
        })
    }
    pub(super) fn tick(&mut self, s: &State) -> Vec<Command> {
        let mut desk = self.shared.desk();
        let commands = std::mem::take(&mut desk.commands);
        if commands.is_empty() {
            // Otherwise it would hide for a moment what was set just now.
            desk.state.clone_from(s)
        }
        if s.position.abs_diff(self.old.position) > 500000 {
            desk.seeked = Some(s.position)
        }
        self.old.position = s.position;
        if &self.old != s {
            desk.changed = Some(s.clone());
            self.old.clone_from(s)
        }
        if (desk.seeked.is_some() || desk.changed.is_some())
            && let Some(waker) = desk.waker.take()
        {
            drop(desk);
            waker.wake()
        }
        commands
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        let waker = {
            let mut desk = self.shared.desk();
            desk.over = true;
            desk.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake()
        }
        // Whoever asked the player to quit gets an answer.
        let _ = self.ended.recv_timeout(Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_status_distinguishes_stop_from_pause_at_zero() {
        for (playing, stopped, expected) in [
            (false, true, "Stopped"),
            (false, false, "Paused"),
            (true, false, "Playing"),
        ] {
            let state = State {
                playing,
                stopped,
                loaded: true,
                can_play: true,
                ..Default::default()
            };
            assert_eq!(status(&state), expected);
        }
        assert_eq!(status(&State::default()), "Stopped");
        assert!(metadata(&State::default()).is_empty());
    }
    #[test]
    fn tray_and_transport_commands_preserve_order() {
        let shared = Shared::default();
        let (tray, player) = (Tray(shared.clone()), Transport(shared.clone()));
        tray.activate(0, 0);
        tray.secondary_activate(0, 0);
        player.play_pause();
        player.next();
        player.previous();
        player.stop();
        let events = std::mem::take(&mut shared.desk().commands);
        assert!(matches!(
            events.as_slice(),
            [
                Command::ToggleWindow,
                Command::Toggle,
                Command::Toggle,
                Command::Next,
                Command::Previous,
                Command::Stop
            ]
        ));
    }
    #[test]
    fn scroll_position_and_volume() {
        let shared = Shared::default();
        let (tray, player) = (Tray(shared.clone()), Transport(shared.clone()));
        let mut volume = 0.5;
        for delta in [120, 120, -120, 120] {
            tray.scroll(delta, "vertical".into());
            let Some(Command::AdjustVolume(step)) = shared.desk().commands.pop() else {
                panic!()
            };
            volume += step;
        }
        assert!((volume - 0.6).abs() < 1e-6);
        let path = "/org/mpris/MediaPlayer2/track/3";
        player.set_position(path.try_into().unwrap(), 12_345_000);
        let Some(Command::Position(id, t)) = shared.desk().commands.pop() else {
            panic!()
        };
        assert_eq!((id.as_str(), t), (path, 12.345));
        // A value that was set is there at once, and stays until the window
        // has taken it over.
        assert!(player.set_volume(f64::NAN).is_err());
        player.set_volume(7.).unwrap();
        player.set_rate(0.1).unwrap();
        let (_end, ended) = mpsc::channel();
        let mut native = Native {
            shared,
            old: State::default(),
            ended,
        };
        assert_eq!(native.tick(&State::default()).len(), 2);
        assert_eq!((player.volume(), player.rate()), (1.5, 0.5));
        assert!(native.tick(&State::default()).is_empty());
        assert_eq!(player.volume(), 0.);
    }
}
