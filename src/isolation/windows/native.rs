//! Shared Win32 errors, UTF-16 strings and owned AppContainer identifiers.
use std::{ffi::OsStr, io, os::windows::ffi::OsStrExt};
use windows_sys::Win32::Security::{FreeSid, PSID};

pub(super) fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(super) fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

pub(super) struct Sid(pub(super) PSID);
impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: CreateAppContainerProfile returns a SID freed with FreeSid.
        unsafe { FreeSid(self.0) };
    }
}
