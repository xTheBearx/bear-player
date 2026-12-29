// GIO dispatches callbacks on the thread-default context. Only the SDL
// thread pumps that context. Callbacks enqueue commands, never borrow SDL.
use super::{Command, State};
use std::{
    cell::RefCell,
    ffi::{CStr, CString, c_char, c_void},
    ptr::null_mut,
};
type P = *mut c_void;
type S = *const c_char;
const PLAYER: &CStr = c"org.mpris.MediaPlayer2.Player";
const PATH: &CStr = c"/org/mpris/MediaPlayer2";
const ITEM: &CStr = c"/StatusNotifierItem";
#[repr(C)]
struct Table {
    call: extern "C" fn(P, S, S, S, S, P, P, P),
    get: extern "C" fn(P, S, S, S, S, P, P) -> P,
    set: extern "C" fn(P, S, S, S, S, P, P, P) -> i32,
    reserved: [usize; 8],
}
static TABLE: Table = Table {
    call,
    get,
    set,
    reserved: [0; 8],
};
#[link(name = "libgio-2.0.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn g_bus_get_sync(bus: i32, cancel: P, error: P) -> P;
    fn g_bus_own_name_on_connection(
        conn: P,
        name: S,
        flags: i32,
        acquired: P,
        lost: P,
        data: P,
        free: P,
    ) -> u32;
    fn g_bus_unown_name(id: u32);
    fn g_bus_watch_name_on_connection(
        conn: P,
        name: S,
        flags: i32,
        appeared: extern "C" fn(P, S, S, P),
        vanished: P,
        data: P,
        free: P,
    ) -> u32;
    fn g_bus_unwatch_name(id: u32);
    fn g_dbus_node_info_new_for_xml(xml: S, error: P) -> P;
    fn g_dbus_node_info_lookup_interface(info: P, name: S) -> P;
    fn g_dbus_node_info_unref(info: P);
    fn g_dbus_connection_register_object(
        conn: P,
        path: S,
        interface: P,
        table: &Table,
        data: P,
        free: P,
        error: P,
    ) -> u32;
    fn g_dbus_connection_unregister_object(conn: P, id: u32) -> i32;
    fn g_dbus_method_invocation_return_value(inv: P, value: P);
    fn g_dbus_connection_emit_signal(
        conn: P,
        dest: S,
        path: S,
        iface: S,
        name: S,
        args: P,
        error: P,
    ) -> i32;
    fn g_dbus_connection_call(
        conn: P,
        dest: S,
        path: S,
        iface: S,
        name: S,
        args: P,
        reply: P,
        flags: i32,
        timeout: i32,
        cancel: P,
        callback: P,
        data: P,
    );
}
#[link(name = "libgobject-2.0.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn g_object_unref(o: P);
}
#[link(name = "libglib-2.0.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn g_main_context_iteration(ctx: P, block: i32) -> i32;
    fn g_variant_new(fmt: S, ...) -> P;
    fn g_variant_get_child(v: P, i: usize, fmt: S, ...);
    fn g_variant_get_string(v: P, n: P) -> S;
    fn g_variant_get_double(v: P) -> f64;
    fn g_variant_get_boolean(v: P) -> i32;
    fn g_variant_builder_new(t: S) -> P;
    fn g_variant_builder_add(b: P, fmt: S, ...);
    fn g_variant_builder_end(b: P) -> P;
    fn g_variant_builder_unref(b: P);
    fn g_variant_new_strv(values: *const S, n: isize) -> P;
}
thread_local! {
 static STATE:RefCell<State>=RefCell::new(State::default());
 static QUEUE:RefCell<Vec<Command>>=const{RefCell::new(vec![])};
}
fn string(v: S) -> String {
    unsafe { CStr::from_ptr(v).to_string_lossy().into_owned() }
}
fn send(cmd: Command) {
    QUEUE.with_borrow_mut(|q| q.push(cmd))
}
extern "C" fn call(_: P, _: S, _: S, _: S, method: S, args: P, inv: P, _: P) {
    // GLib validates all incoming signatures against mpris.xml.
    unsafe {
        send(command(method, args));
        g_dbus_method_invocation_return_value(inv, null_mut());
    }
}
unsafe fn command(method: S, args: P) -> Command {
    unsafe {
        let mut n = 0i64;
        let mut text: S = std::ptr::null();
        match string(method).as_str() {
            "Play" => Command::Play,
            "Pause" => Command::Pause,
            "PlayPause" | "SecondaryActivate" => Command::Toggle,
            "Next" => Command::Next,
            "Previous" => Command::Previous,
            "Stop" => Command::Stop,
            "Quit" => Command::Quit,
            "Activate" => Command::ToggleWindow,
            "Seek" => {
                g_variant_get_child(args, 0, c"x".as_ptr(), &mut n);
                Command::Jump(n as f64 / 1e6)
            }
            "SetPosition" => {
                g_variant_get_child(args, 0, c"&o".as_ptr(), &mut text);
                g_variant_get_child(args, 1, c"x".as_ptr(), &mut n);
                Command::Position(string(text), n as f64 / 1e6)
            }
            "OpenUri" => {
                g_variant_get_child(args, 0, c"&s".as_ptr(), &mut text);
                Command::Open(string(text))
            }
            "Scroll" => {
                let mut delta = 0i32;
                g_variant_get_child(args, 0, c"i".as_ptr(), &mut delta);
                // Several wheel events can arrive before the next player
                // snapshot. Apply each step against the current volume.
                Command::AdjustVolume(delta.signum() as f32 * 0.05)
            }
            _ => Command::Raise,
        }
    }
}
fn text(v: &str) -> P {
    let c = CString::new(v).unwrap_or_default();
    unsafe { g_variant_new(c"s".as_ptr(), c.as_ptr()) }
}
fn names(v: &[&CStr]) -> P {
    let list = v.iter().map(|c| c.as_ptr()).collect::<Vec<_>>();
    unsafe { g_variant_new_strv(list.as_ptr(), list.len() as isize) }
}
fn map(items: &[(&CStr, P)]) -> P {
    unsafe {
        let b = g_variant_builder_new(c"a{sv}".as_ptr());
        for (k, v) in items {
            g_variant_builder_add(b, c"{sv}".as_ptr(), k.as_ptr(), *v)
        }
        let result = g_variant_builder_end(b);
        g_variant_builder_unref(b);
        result
    }
}
/// The icon in two sizes as rows of alpha, red, green and blue.
fn picture() -> P {
    unsafe {
        let list = g_variant_builder_new(c"a(iiay)".as_ptr());
        let Some((rgb, n)) = super::icon() else {
            let empty = g_variant_builder_end(list);
            g_variant_builder_unref(list);
            return empty;
        };
        for size in [32, 64] {
            let k = n / size;
            let bytes = g_variant_builder_new(c"ay".as_ptr());
            for i in 0..size * size {
                g_variant_builder_add(bytes, c"y".as_ptr(), 255i32);
                for c in 0..3 {
                    let at = |j| 3 * ((i / size * k + j / k) * n + i % size * k + j % k) + c;
                    let sum: usize = (0..k * k).map(|j| rgb[at(j)] as usize).sum();
                    g_variant_builder_add(bytes, c"y".as_ptr(), (sum / (k * k)) as i32)
                }
            }
            g_variant_builder_add(list, c"(iiay)".as_ptr(), size as i32, size as i32, bytes);
            g_variant_builder_unref(bytes)
        }
        let result = g_variant_builder_end(list);
        g_variant_builder_unref(list);
        result
    }
}
fn property(s: &State, name: &str) -> P {
    unsafe {
        match name {
            "Identity" | "Title" => text("Bear Player"),
            "DesktopEntry" | "Id" => text("bear-player"),
            "Category" => text("ApplicationStatus"),
            "Status" => text("Active"),
            // The program may run without being installed, so that no icon has
            // its name. An empty name asks for the picture.
            "IconName" => text(""),
            "IconPixmap" => picture(),
            "WindowId" => g_variant_new(c"u".as_ptr(), 0u32),
            "SupportedUriSchemes" => names(&[c"file", c"http", c"https", c"rtsp", c"rtp"]),
            "SupportedMimeTypes" => names(&[
                c"audio/mpeg",
                c"video/mp4",
                c"audio/ogg",
                c"video/x-matroska",
                c"audio/flac",
            ]),
            "PlaybackStatus" => text(if !s.loaded || s.stopped {
                "Stopped"
            } else if s.playing {
                "Playing"
            } else {
                "Paused"
            }),
            "LoopStatus" => text(s.repeat),
            "Rate" | "Volume" | "MinimumRate" | "MaximumRate" => g_variant_new(
                c"d".as_ptr(),
                match name {
                    "Rate" => s.speed,
                    "Volume" => s.volume,
                    "MinimumRate" => 0.5,
                    _ => 2.0,
                },
            ),
            "Position" => g_variant_new(c"x".as_ptr(), s.position),
            "Metadata" if !s.loaded => map(&[]),
            "Metadata" => map(&[
                (
                    c"mpris:trackid",
                    g_variant_new(
                        c"o".as_ptr(),
                        CString::new(s.track.as_str()).unwrap_or_default().as_ptr(),
                    ),
                ),
                (c"mpris:length", g_variant_new(c"x".as_ptr(), s.length)),
                (c"xesam:title", text(&s.title)),
            ]),
            _ => g_variant_new(
                c"b".as_ptr(),
                i32::from(match name {
                    "CanQuit" | "CanRaise" | "CanControl" => true,
                    "CanPlay" => s.can_play,
                    "CanPause" => s.loaded && !s.stopped,
                    "CanGoNext" | "CanGoPrevious" => s.next,
                    "CanSeek" => s.seek,
                    "Shuffle" => s.shuffle,
                    _ => false,
                }),
            ),
        }
    }
}
extern "C" fn get(_: P, _: S, _: S, _: S, k: S, _: P, _: P) -> P {
    STATE.with_borrow(|s| property(s, &string(k)))
}
extern "C" fn set(_: P, _: S, _: S, _: S, k: S, v: P, _: P, _: P) -> i32 {
    unsafe {
        match string(k).as_str() {
            "Shuffle" => send(Command::Shuffle(g_variant_get_boolean(v) != 0)),
            "Volume" => send(Command::Volume(g_variant_get_double(v) as f32)),
            "Rate" => send(Command::Speed(g_variant_get_double(v))),
            "LoopStatus" => {
                let value = string(g_variant_get_string(v, null_mut()));
                send(Command::Repeat(value == "Track", value == "Playlist"))
            }
            _ => return 0,
        }
    }
    1
}
// The panel may start later than the player or acquire a new bus owner
// after restarting. Register once for each appearance, targeting that owner.
extern "C" fn register_tray(conn: P, name: S, owner: S, _: P) {
    unsafe {
        g_dbus_connection_call(
            conn,
            owner,
            c"/StatusNotifierWatcher".as_ptr(),
            name,
            c"RegisterStatusNotifierItem".as_ptr(),
            g_variant_new(c"(s)".as_ptr(), ITEM.as_ptr()),
            null_mut(),
            0,
            3000,
            null_mut(),
            null_mut(),
            null_mut(),
        );
    }
}
pub(super) struct Native {
    conn: P,
    owner: u32,
    watcher: u32,
    ids: Vec<u32>,
    old: State,
}
impl Native {
    pub(super) fn new() -> Option<Self> {
        if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
            return None;
        }
        unsafe {
            let conn = g_bus_get_sync(2, null_mut(), null_mut());
            if conn.is_null() {
                return None;
            }
            let mut service = Self {
                conn,
                owner: 0,
                watcher: 0,
                ids: vec![],
                old: State::default(),
            };
            let xml = CString::new(include_str!("mpris.xml")).ok()?;
            let node = g_dbus_node_info_new_for_xml(xml.as_ptr(), null_mut());
            if node.is_null() {
                return None;
            }
            for (path, name) in [
                (PATH, c"org.mpris.MediaPlayer2"),
                (PATH, PLAYER),
                (ITEM, c"org.kde.StatusNotifierItem"),
            ] {
                let iface = g_dbus_node_info_lookup_interface(node, name.as_ptr());
                if !iface.is_null() {
                    let id = g_dbus_connection_register_object(
                        conn,
                        path.as_ptr(),
                        iface,
                        &TABLE,
                        null_mut(),
                        null_mut(),
                        null_mut(),
                    );
                    if id != 0 {
                        service.ids.push(id)
                    }
                }
            }
            g_dbus_node_info_unref(node);
            if service.ids.len() != 3 {
                return None;
            }
            service.owner = g_bus_own_name_on_connection(
                conn,
                c"org.mpris.MediaPlayer2.bearplayer".as_ptr(),
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            service.watcher = g_bus_watch_name_on_connection(
                conn,
                c"org.kde.StatusNotifierWatcher".as_ptr(),
                0,
                register_tray,
                null_mut(),
                null_mut(),
                null_mut(),
            );
            Some(service)
        }
    }
    pub(super) fn tick(&mut self, s: &State) -> Vec<Command> {
        unsafe {
            let emit = |iface: &CStr, name: &CStr, args: P| {
                g_dbus_connection_emit_signal(
                    self.conn,
                    std::ptr::null(),
                    PATH.as_ptr(),
                    iface.as_ptr(),
                    name.as_ptr(),
                    args,
                    null_mut(),
                );
            };
            if s.position.abs_diff(self.old.position) > 500000 {
                emit(
                    PLAYER,
                    c"Seeked",
                    g_variant_new(c"(x)".as_ptr(), s.position),
                )
            }
            self.old.position = s.position;
            if &self.old != s {
                let list = [
                    c"PlaybackStatus",
                    c"Metadata",
                    c"Volume",
                    c"Rate",
                    c"LoopStatus",
                    c"Shuffle",
                    c"CanSeek",
                    c"CanPlay",
                    c"CanPause",
                    c"CanGoNext",
                    c"CanGoPrevious",
                ];
                let values = list.map(|k| (k, property(s, k.to_str().unwrap_or_default())));
                emit(
                    c"org.freedesktop.DBus.Properties",
                    c"PropertiesChanged",
                    g_variant_new(
                        c"(s@a{sv}@as)".as_ptr(),
                        PLAYER.as_ptr(),
                        map(&values),
                        names(&[]),
                    ),
                );
                self.old = s.clone();
            }
            STATE.with_borrow_mut(|snapshot| snapshot.clone_from(s));
            for _ in 0..16 {
                if g_main_context_iteration(null_mut(), 0) == 0 {
                    break;
                }
            }
            QUEUE.with_borrow_mut(std::mem::take)
        }
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        unsafe {
            if self.watcher != 0 {
                g_bus_unwatch_name(self.watcher)
            }
            if self.owner != 0 {
                g_bus_unown_name(self.owner)
            }
            for &id in &self.ids {
                g_dbus_connection_unregister_object(self.conn, id);
            }
            g_object_unref(self.conn)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_status_distinguishes_stop_from_pause_at_zero() {
        unsafe extern "C" {
            fn g_variant_unref(value: P);
        }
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
            unsafe {
                let value = property(&state, "PlaybackStatus");
                assert_eq!(string(g_variant_get_string(value, null_mut())), expected);
                g_variant_unref(value);
            }
        }
    }
    #[test]
    fn tray_and_transport_commands_preserve_order() {
        for name in [
            c"Activate",
            c"SecondaryActivate",
            c"PlayPause",
            c"Next",
            c"Previous",
            c"Stop",
        ] {
            send(unsafe { command(name.as_ptr(), null_mut()) });
        }
        let events = QUEUE.with_borrow_mut(std::mem::take);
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
    fn decode_scroll_and_position_variants() {
        unsafe extern "C" {
            fn g_variant_unref(value: P);
        }
        unsafe {
            let mut volume = 0.5;
            for delta in [120i32, 120, -120, 120] {
                let args = g_variant_new(c"(is)".as_ptr(), delta, c"vertical".as_ptr());
                let event = command(c"Scroll".as_ptr(), args);
                g_variant_unref(args);
                let Command::AdjustVolume(step) = event else {
                    panic!()
                };
                volume += step;
            }
            assert!((volume - 0.6).abs() < 1e-6);
            let path = c"/org/mpris/MediaPlayer2/track/3";
            let args = g_variant_new(c"(ox)".as_ptr(), path.as_ptr(), 12_345_000i64);
            let event = command(c"SetPosition".as_ptr(), args);
            g_variant_unref(args);
            let Command::Position(id, t) = event else {
                panic!()
            };
            assert_eq!(id, path.to_str().unwrap());
            assert_eq!(t, 12.345);
        }
    }
}
