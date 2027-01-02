//! Wait on a one-shot inotify watch and the read end of a cancellation pipe.
use super::Notice;
use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub(super) type Cancel = OwnedFd;
pub(super) type Signal = OwnedFd;
pub(super) struct Listener(OwnedFd);

pub(super) fn pair() -> Option<(Cancel, Signal)> {
    let mut fds = [-1; 2];
    // SAFETY: pipe2 initializes both independent descriptors on success.
    // Only the monitor holds the writer. Closing it wakes poll via POLLHUP.
    unsafe {
        if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            return None;
        }
        Some((OwnedFd::from_raw_fd(fds[1]), OwnedFd::from_raw_fd(fds[0])))
    }
}

pub(super) fn arm(root: &Path) -> Option<Listener> {
    let path = CString::new(root.as_os_str().as_bytes()).ok()?;
    let mask = libc::IN_ONLYDIR
        | libc::IN_CREATE
        | libc::IN_MOVED_TO
        | libc::IN_MOVED_FROM
        | libc::IN_DELETE
        | libc::IN_DELETE_SELF
        | libc::IN_MOVE_SELF;
    // SAFETY: a nonnegative return gives us a fresh descriptor. The
    // terminated directory name and descriptor outlive inotify_add_watch.
    unsafe {
        let fd = libc::inotify_init1(libc::IN_CLOEXEC);
        if fd < 0 {
            return None;
        }
        let watch = OwnedFd::from_raw_fd(fd);
        (libc::inotify_add_watch(fd, path.as_ptr(), mask) >= 0).then_some(Listener(watch))
    }
}

impl Listener {
    pub(super) fn wait(self, stop: &Signal) -> Notice {
        let mut fds = [stop, &self.0].map(|fd| libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
        loop {
            // SAFETY: poll borrows both open descriptors and can write
            // exactly two pollfd results. Dropping self removes the watch.
            if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } >= 0 {
                return if fds[0].revents != 0 {
                    Notice::Stop
                } else if fds[1].revents & libc::POLLIN != 0 {
                    Notice::Changed
                } else {
                    Notice::Unavailable
                };
            }
            if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                return Notice::Unavailable;
            }
        }
    }
}
