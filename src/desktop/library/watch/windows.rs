//! Wake on a direct child's filename change or a manual cancellation event.
use super::Notice;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::null;
use std::sync::Arc;
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
    Storage::FileSystem::{
        FILE_NOTIFY_CHANGE_FILE_NAME, FindCloseChangeNotification, FindFirstChangeNotificationW,
    },
    System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects},
};

pub(super) type Signal = Arc<OwnedHandle>;
pub(super) struct Cancel(Signal);
pub(super) struct Listener(HANDLE);

pub(super) fn pair() -> Option<(Cancel, Signal)> {
    // SAFETY: null selects default attributes and an unnamed event.
    // A successful call returns one owned, non-inheritable handle.
    let event = unsafe {
        let raw = CreateEventW(null(), 1, 0, null());
        if raw.is_null() {
            return None;
        }
        Arc::new(OwnedHandle::from_raw_handle(raw))
    };
    Some((Cancel(event.clone()), event))
}

impl Drop for Cancel {
    fn drop(&mut self) {
        // SAFETY: both the wait and this signal own a live event reference.
        unsafe { SetEvent(self.0.as_raw_handle()) };
    }
}

pub(super) fn arm(root: &Path) -> Option<Listener> {
    let mut name: Vec<u16> = root.as_os_str().encode_wide().collect();
    if name.contains(&0) {
        return None;
    }
    name.push(0);
    // SAFETY: the UTF-16 path stays terminated and alive for the call.
    let raw =
        unsafe { FindFirstChangeNotificationW(name.as_ptr(), 0, FILE_NOTIFY_CHANGE_FILE_NAME) };
    if raw == INVALID_HANDLE_VALUE {
        None
    } else {
        Some(Listener(raw))
    }
}

impl Listener {
    pub(super) fn wait(self, stop: &Signal) -> Notice {
        let handles = [stop.as_raw_handle(), self.0];
        // SAFETY: both handles stay open throughout the wait. Index zero
        // gives cancellation priority over a simultaneous directory change.
        match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) } {
            WAIT_OBJECT_0 => Notice::Stop,
            next if next == WAIT_OBJECT_0 + 1 => Notice::Changed,
            _ => Notice::Unavailable,
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // SAFETY: this worker owns exactly one change handle. Unlike an
        // event it must be closed with FindCloseChangeNotification.
        unsafe { FindCloseChangeNotification(self.0) };
    }
}
