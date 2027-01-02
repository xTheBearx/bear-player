// A hidden top-level window receives tray callbacks and the shell's
// TaskbarCreated broadcast. Leave foreground media keys to SDL.
use super::protocol::Command;
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{WM_SETTINGCHANGE, WM_THEMECHANGED};
type Handle = *mut c_void;
#[repr(C)]
struct Class {
    style: u32,
    proc: extern "system" fn(Handle, u32, usize, isize) -> isize,
    extra: i32,
    window: i32,
    module: Handle,
    icon: Handle,
    cursor: Handle,
    brush: Handle,
    menu: *const u16,
    name: *const u16,
}
#[repr(C)]
struct Notify {
    size: u32,
    window: Handle,
    id: u32,
    flags: u32,
    callback: u32,
    icon: Handle,
    tip: [u16; 128],
    state: u32,
    mask: u32,
    info: [u16; 256],
    version: u32,
    title: [u16; 64],
    kind: u32,
    guid: [u32; 4],
    balloon: Handle,
}
#[repr(C)]
struct Message {
    window: Handle,
    kind: u32,
    w: usize,
    l: isize,
    time: u32,
    x: i32,
    y: i32,
    private: u32,
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(module: *const u16) -> Handle;
    fn GetCurrentProcess() -> Handle;
    fn SetProcessInformation(process: Handle, class: i32, data: *const u32, size: u32) -> i32;
}
/// Windows saves power on programs that are not in front: it gives them slower
/// processors and lets them sleep too long. A film on another screen needs
/// both all the time.
pub(super) fn full_speed() {
    const THROTTLING: i32 = 4;
    // The speed, and the exact clock, which older versions do not know.
    for what in [1u32, 4] {
        let state = [1, what, 0];
        // SAFETY: the structure has three numbers, and the call only reads it.
        // An old version that does not know it does nothing.
        unsafe { SetProcessInformation(GetCurrentProcess(), THROTTLING, state.as_ptr(), 12) };
    }
}
#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn RegisterHotKey(window: Handle, id: i32, modifiers: u32, key: u32) -> i32;
    fn UnregisterHotKey(window: Handle, id: i32) -> i32;
    fn RegisterClassW(class: &Class) -> u16;
    fn UnregisterClassW(name: *const u16, instance: Handle) -> i32;
    fn CreateWindowExW(
        style: u32,
        class: *const u16,
        name: *const u16,
        flags: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: Handle,
    ) -> Handle;
    fn DestroyWindow(h: Handle) -> i32;
    fn DefWindowProcW(h: Handle, msg: u32, w: usize, l: isize) -> isize;
    fn LoadIconW(instance: Handle, name: *const u16) -> Handle;
    fn PeekMessageW(msg: *mut Message, window: Handle, min: u32, max: u32, remove: u32) -> i32;
    fn DispatchMessageW(msg: *const Message) -> isize;
    fn CreatePopupMenu() -> Handle;
    fn AppendMenuW(menu: Handle, flags: u32, id: usize, title: *const u16) -> i32;
    fn GetCursorPos(point: *mut i32) -> i32;
    fn SetForegroundWindow(h: Handle) -> i32;
    fn TrackPopupMenu(
        menu: Handle,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        h: Handle,
        rect: Handle,
    ) -> i32;
    fn DestroyMenu(menu: Handle) -> i32;
}
#[link(name = "shell32")]
unsafe extern "system" {
    fn Shell_NotifyIconW(action: u32, data: *const Notify) -> i32;
}
const WM_HOTKEY: u32 = 0x312;
const MOD_NOREPEAT: u32 = 0x4000;
const MEDIA: [u32; 4] = [0xb0, 0xb1, 0xb2, 0xb3];
fn media_command(key: usize) -> Option<Command> {
    Some(match key {
        0xb0 => Command::Next,
        0xb1 => Command::Previous,
        0xb2 => Command::Stop,
        0xb3 => Command::Toggle,
        _ => return None,
    })
}
const CALLBACK: u32 = 0x8001;
thread_local! {
    static QUEUE: RefCell<Vec<Command>> = const { RefCell::new(vec![]) };
    static TASKBAR: Cell<u32> = const { Cell::new(0) };
    static RECREATE: Cell<bool> = const { Cell::new(false) };
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

const TRAY_ENTRIES: [(&str, Command); 6] = [
    ("Show Bear Player", Command::Raise),
    ("Play / pause", Command::Toggle),
    ("Previous", Command::Previous),
    ("Next", Command::Next),
    ("Stop", Command::Stop),
    ("Quit", Command::Quit),
];
fn tray_action(chosen: i32) -> Option<Command> {
    let index = usize::try_from(chosen).ok()?.checked_sub(1)?;
    TRAY_ENTRIES
        .into_iter()
        .nth(index)
        .map(|(_, action)| action)
}

fn show_tray_menu(h: Handle) -> Option<Command> {
    // SAFETY: the callback provides the window. All title pointers remain
    // valid for their calls, and the popup is destroyed after tracking.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        for (i, (title, _)) in TRAY_ENTRIES.iter().enumerate() {
            AppendMenuW(menu, 0, i + 1, wide(title).as_ptr());
        }
        let mut point = [0; 2];
        GetCursorPos(point.as_mut_ptr());
        SetForegroundWindow(h);
        let chosen = TrackPopupMenu(menu, 0x102, point[0], point[1], 0, h, null_mut());
        DestroyMenu(menu);
        tray_action(chosen)
    }
}
fn tray_callback(h: Handle, message: u32) -> Option<Command> {
    match message {
        0x202 => Some(Command::ToggleWindow),
        0x208 => Some(Command::Toggle),
        0x205 => show_tray_menu(h),
        _ => None,
    }
}
fn queue(command: Command) {
    QUEUE.with_borrow_mut(|q| q.push(command));
    // A hidden tray window receives native messages during SDL_WaitEvent.
    // Post the wake only after releasing the queue borrow.
    crate::wake::changed();
}

extern "system" fn handle(h: Handle, msg: u32, w: usize, l: isize) -> isize {
    if matches!(msg, WM_SETTINGCHANGE | WM_THEMECHANGED) {
        // The appearance worker requests a draw only if a value changed.
        QUEUE.with_borrow_mut(|q| q.push(Command::Appearance));
        crate::wake::notify();
    }
    if msg != 0 && msg == TASKBAR.get() {
        RECREATE.set(true);
        crate::wake::notify();
        return 0;
    }
    if msg == WM_HOTKEY {
        if let Some(action) = media_command(w) {
            queue(action);
        }
        return 0;
    }
    if msg != CALLBACK {
        // SAFETY: forward the original arguments of the window callback.
        return unsafe { DefWindowProcW(h, msg, w, l) };
    }
    let action = tray_callback(h, l as u32);
    if let Some(action) = action {
        queue(action);
    }
    0
}
pub(super) struct Native {
    icon: Notify,
    retry_icon: Option<Instant>,
    background: bool,
    registered: [bool; 4],
    module: Handle,
}
impl Native {
    fn register_class(module: Handle, name: &[u16]) -> Option<Handle> {
        // SAFETY: new supplies the current module and the terminated class name.
        unsafe {
            let mut icon = LoadIconW(module, 1usize as *const u16);
            if icon.is_null() {
                icon = LoadIconW(null_mut(), 32512usize as *const u16)
            }
            let class = Class {
                style: 0,
                proc: handle,
                extra: 0,
                window: 0,
                module,
                icon,
                cursor: null_mut(),
                brush: null_mut(),
                menu: null_mut(),
                name: name.as_ptr(),
            };
            if RegisterClassW(&class) == 0 {
                return None;
            }
            Some(icon)
        }
    }

    fn create_window(module: Handle, name: &[u16]) -> Option<Handle> {
        // SAFETY: this thread just registered the class under this name and module.
        unsafe {
            TASKBAR.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
            RECREATE.set(false);
            let h = CreateWindowExW(
                0x80, // WS_EX_TOOLWINDOW, excluded from the taskbar and Alt+Tab
                name.as_ptr(),
                name.as_ptr(),
                0x80000000, // WS_POPUP, initially hidden
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                module,
                null_mut(),
            );
            if h.is_null() {
                UnregisterClassW(name.as_ptr(), module);
                return None;
            }
            Some(h)
        }
    }

    pub(super) fn new() -> Option<Self> {
        // SAFETY: a null name requests the module for this process.
        let module = unsafe { GetModuleHandleW(null_mut()) };
        let name = wide("BearPlayerTray");
        let icon = Self::register_class(module, &name)?;
        let h = Self::create_window(module, &name)?;
        // SAFETY: Notify is a C structure of integers and nullable pointers.
        let mut data: Notify = unsafe { std::mem::zeroed() };
        data.size = std::mem::size_of::<Notify>() as u32;
        data.window = h;
        data.id = 1;
        data.flags = 7;
        data.callback = CALLBACK;
        data.icon = icon;
        for (d, v) in data.tip.iter_mut().zip(wide("Bear Player")) {
            *d = v
        }
        let mut tray = Self {
            icon: data,
            retry_icon: None,
            module,
            background: false,
            registered: [false; 4],
        };
        tray.add_icon();
        Some(tray)
    }
    fn add_icon(&mut self) {
        // Retain the hotkey window even if Explorer is not ready.
        self.retry_icon = (unsafe { Shell_NotifyIconW(0, &self.icon) } == 0)
            .then(|| Instant::now() + Duration::from_secs(5));
    }
    pub(super) fn background_keys(&mut self, enable: bool) {
        if self.background == enable {
            return;
        }
        self.background = enable;
        // Some keys may already belong to another player. Only release
        // successful registrations, and retry on the next focus change.
        for (owned, key) in self.registered.iter_mut().zip(MEDIA) {
            unsafe {
                if enable {
                    *owned = RegisterHotKey(self.icon.window, key as i32, MOD_NOREPEAT, key) != 0;
                } else if *owned {
                    UnregisterHotKey(self.icon.window, key as i32);
                    *owned = false;
                }
            }
        }
    }
    pub(super) fn deadline(&self) -> Option<Duration> {
        self.retry_icon
            .map(|when| when.saturating_duration_since(Instant::now()))
    }
    pub(super) fn commands(&mut self) -> Vec<Command> {
        unsafe {
            let mut msg: Message = std::mem::zeroed();
            for _ in 0..32 {
                if PeekMessageW(&mut msg, self.icon.window, 0, 0, 1) == 0 {
                    break;
                }
                DispatchMessageW(&msg);
            }
        }
        if RECREATE.replace(false) || self.retry_icon.is_some_and(|t| Instant::now() >= t) {
            self.add_icon();
        }
        QUEUE.with_borrow_mut(std::mem::take)
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        self.background_keys(false);
        unsafe {
            Shell_NotifyIconW(2, &self.icon);
            DestroyWindow(self.icon.window);
            UnregisterClassW(wide("BearPlayerTray").as_ptr(), self.module);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn taskbar_restart_coalesces_without_transport_commands() {
        TASKBAR.set(0xc037);
        for _ in 0..2 {
            handle(null_mut(), 0xc037, 0, 0);
        }
        assert!(RECREATE.replace(false));
        assert!(!RECREATE.replace(false));
        assert!(QUEUE.with_borrow(Vec::is_empty));
        TASKBAR.set(0);
    }
    #[test]
    fn media_messages_route_once_and_ignore_unrelated_ids() {
        for key in MEDIA.into_iter().chain([0x41]) {
            handle(null_mut(), WM_HOTKEY, key as usize, 0);
        }
        let commands = QUEUE.with_borrow_mut(std::mem::take);
        assert!(matches!(
            commands.as_slice(),
            [
                Command::Next,
                Command::Previous,
                Command::Stop,
                Command::Toggle
            ]
        ));
    }

    #[test]
    fn tray_numbering_reserves_zero_for_dismissal() {
        assert!(tray_action(0).is_none());
        assert!(matches!(tray_action(1), Some(Command::Raise)));
        assert!(matches!(tray_action(6), Some(Command::Quit)));
        assert!(tray_action(7).is_none());
    }
}
