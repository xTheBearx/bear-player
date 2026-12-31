//! A fresh least-privilege AppContainer for each local decoder. The parent
//! sends IPC pipes and one read-only file handle, never a user-supplied
//! path. The decoder gets no capabilities (including network access).
use std::{
    ffi::{OsStr, c_void},
    fs::File,
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::ExitStatusExt,
    },
    process::ExitStatus,
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::{
    Foundation::{
        DuplicateHandle, HANDLE, HANDLE_FLAG_INHERIT, LocalFree, SetHandleInformation,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        FreeSid, GetTokenInformation,
        Isolation::{CreateAppContainerProfile, DeleteAppContainerProfile},
        PSID, SECURITY_ATTRIBUTES, SECURITY_CAPABILITIES, SECURITY_MAX_SID_SIZE, TOKEN_QUERY,
        TOKEN_USER, TokenIsAppContainer, TokenUser,
    },
    Storage::FileSystem::{
        CreateDirectoryW, FILE_GENERIC_READ, FILE_TYPE_DISK, GetFileType,
        GetVolumeInformationByHandleW,
    },
    System::{
        JobObjects::*, Pipes::CreatePipe, SystemInformation::GetSystemWindowsDirectoryW,
        Threading::*,
    },
};

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

fn current_token() -> io::Result<OwnedHandle> {
    let mut raw = null_mut();
    // SAFETY: OpenProcessToken returns an owned token handle on success.
    unsafe {
        check(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw))?;
        Ok(OwnedHandle::from_raw_handle(raw))
    }
}

fn media_copy(source: HANDLE, inherit: bool) -> io::Result<File> {
    let mut handle = null_mut();
    // SAFETY: DuplicateHandle validates the source in the current process
    // and gives us a new owned handle. Only a regular disk file is accepted.
    unsafe {
        let me = GetCurrentProcess();
        check(DuplicateHandle(
            me,
            source,
            me,
            &mut handle,
            FILE_GENERIC_READ,
            inherit.into(),
            0,
        ))?;
        let owned = OwnedHandle::from_raw_handle(handle);
        if GetFileType(handle) != FILE_TYPE_DISK {
            return Err(io::Error::other("Expected a disk file"));
        }
        let file = File::from(owned);
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("Expected a regular file"));
        }
        Ok(file)
    }
}

/// Called once at worker startup. Do not take ownership of an arbitrary
/// handle number supplied by a command line or environment.
pub(super) fn input() -> io::Result<File> {
    let token = current_token()?;
    let mut yes = 0u32;
    let mut size = 0;
    // SAFETY: TokenIsAppContainer returns a DWORD. The token stays open.
    unsafe {
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenIsAppContainer,
            (&mut yes as *mut u32).cast(),
            size_of_val(&yes) as u32,
            &mut size,
        ))?;
    }
    static USED: AtomicBool = AtomicBool::new(false);
    if yes != 1 || USED.swap(true, Ordering::Relaxed) {
        return Err(io::Error::other("Missing or reused decoder container"));
    }
    let n = std::env::var(super::windows_env::INPUT)
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|v| *v != 0 && *v <= u32::MAX as usize)
        .ok_or_else(|| io::Error::other("Missing decoder file handle"))?;
    media_copy(n as HANDLE, false)
}

struct Profile(Vec<u16>);
impl Drop for Profile {
    fn drop(&mut self) {
        // SAFETY: unique name owned by this one successfully created profile.
        unsafe { DeleteAppContainerProfile(self.0.as_ptr()) };
    }
}
struct Sid(PSID);
impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: CreateAppContainerProfile returns a SID freed with FreeSid.
        unsafe { FreeSid(self.0) };
    }
}

fn profile(name: &str) -> io::Result<(Profile, Sid)> {
    let name = wide(name);
    let label = wide("Bear Player decoder");
    let mut sid = null_mut();
    // SAFETY: strings are NUL-terminated, the capability array is empty and
    // sid is an out-parameter. A collision fails rather than reusing a profile.
    let hr = unsafe {
        CreateAppContainerProfile(
            name.as_ptr(),
            label.as_ptr(),
            label.as_ptr(),
            null(),
            0,
            &mut sid,
        )
    };
    if hr < 0 {
        return Err(io::Error::other(format!(
            "Cannot create decoder container ({hr:#x})"
        )));
    }
    Ok((Profile(name), Sid(sid)))
}

/// SAFETY: sid must be valid for the duration of this call.
unsafe fn sid_text(sid: PSID) -> io::Result<String> {
    let mut ptr = null_mut();
    // SAFETY: the caller supplies a valid SID. On success the API allocated
    // a NUL-terminated string, freed exactly once with LocalFree.
    unsafe {
        check(ConvertSidToStringSidW(sid, &mut ptr))?;
        let mut n = 0;
        while *ptr.add(n) != 0 {
            n += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, n));
        LocalFree(ptr.cast());
        Ok(text)
    }
}

fn user_sid() -> io::Result<String> {
    let token = current_token()?;
    #[repr(C)]
    struct User {
        header: TOKEN_USER,
        sid: [u8; SECURITY_MAX_SID_SIZE as usize],
    }
    let mut buf = std::mem::MaybeUninit::<User>::uninit();
    let mut len = 0;
    // SAFETY: aligned storage for TOKEN_USER and its variable-length SID.
    // Read only the initialized header, with the backing buffer still live.
    unsafe {
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buf.as_mut_ptr().cast(),
            size_of::<User>() as u32,
            &mut len,
        ))?;
        sid_text((*buf.as_ptr()).header.User.Sid)
    }
}

fn private_folder(folder: &std::path::Path, sid: &Sid) -> io::Result<()> {
    let path = wide(folder);
    let user = user_sid()?;
    // SAFETY: profile() allocated this SID, which is still owned by sid.
    let decoder = unsafe { sid_text(sid.0)? };
    // Protected DACL. Only the parent user and SYSTEM can write. Both
    // directory and file inherit the same permissions.
    let dacl = wide(format!(
        "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{user})(A;OICI;FRFX;;;{decoder})"
    ));
    let mut attr = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        ..Default::default()
    };
    // SAFETY: the strings are terminated, and attr owns the descriptor
    // until after CreateDirectoryW has consumed it, including on failure.
    unsafe {
        check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            dacl.as_ptr(),
            SDDL_REVISION_1,
            &mut attr.lpSecurityDescriptor,
            null_mut(),
        ))?;
        let made = check(CreateDirectoryW(path.as_ptr(), &attr));
        LocalFree(attr.lpSecurityDescriptor);
        made?;
    }
    Ok(())
}

fn require_permissions(destination: &File) -> io::Result<()> {
    let mut flags = 0;
    // SAFETY: the output mask is writable and all optional buffers omitted.
    unsafe {
        check(GetVolumeInformationByHandleW(
            destination.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            &mut flags,
            null_mut(),
            0,
        ))?;
    }
    const FILE_PERSISTENT_ACLS: u32 = 8;
    if flags & FILE_PERSISTENT_ACLS == 0 {
        return Err(io::Error::other(
            "Decoder staging requires filesystem permissions",
        ));
    }
    Ok(())
}

/// The installed app may live under the user's private AppData. Give the
/// decoder read/execute access to a disposable copy, never to the installed
/// directory, a downloads folder, or the user's library.
fn stage(dir: &tempfile::TempDir, sid: &Sid) -> io::Result<Vec<u16>> {
    let folder = dir.path().join("code");
    private_folder(&folder, sid)?;
    let exe = folder.join("bear-player.exe");
    let mut destination = File::create_new(&exe)?;
    require_permissions(&destination)?;
    // Copy just the stream, so the destination keeps its inherited ACL.
    io::copy(&mut File::open(std::env::current_exe()?)?, &mut destination)?;
    Ok(wide(exe))
}

fn job(memory_bytes: usize) -> io::Result<OwnedHandle> {
    let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
            LimitFlags: JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
            ActiveProcessLimit: 1,
            ..Default::default()
        },
        ProcessMemoryLimit: memory_bytes,
        ..Default::default()
    };
    // SAFETY: the unnamed job is exclusively owned. SetInformationJobObject
    // gets the matching class, size and pointer to the live limit structure.
    unsafe {
        let raw = CreateJobObjectW(null(), null());
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        check(SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))?;
        Ok(handle)
    }
}

fn pipe(bytes: u32) -> io::Result<(File, File)> {
    let (mut read, mut write) = (null_mut(), null_mut());
    // SAFETY: success creates two distinct owned, non-inheritable handles.
    unsafe {
        check(CreatePipe(&mut read, &mut write, null(), bytes))?;
        Ok((File::from_raw_handle(read), File::from_raw_handle(write)))
    }
}

fn environment(media: &File) -> io::Result<Vec<u16>> {
    let mut root = [0u16; 512];
    // SAFETY: the size is in UTF-16 units and matches the buffer.
    let n = unsafe { GetSystemWindowsDirectoryW(root.as_mut_ptr(), root.len() as u32) } as usize;
    if n == 0 || n >= root.len() {
        return Err(io::Error::last_os_error());
    }
    let local = std::env::var_os("LOCALAPPDATA").unwrap_or_default();
    let local: Vec<_> = local.encode_wide().collect();
    let handle = media.as_raw_handle() as usize;
    super::windows_env::block(handle, &local, &root[..n])
}

pub(super) struct Process {
    child: OwnedHandle,
    job: OwnedHandle,
    _profile: Profile,
    _dir: tempfile::TempDir,
}

impl Process {
    pub(super) fn kill(&self) -> io::Result<()> {
        // SAFETY: the job handle stays open across the call.
        check(unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) })
    }
    fn status(&self, timeout: u32) -> io::Result<Option<ExitStatus>> {
        let mut code = 0;
        // SAFETY: child is a process handle and code is an output DWORD.
        unsafe {
            match WaitForSingleObject(self.child.as_raw_handle(), timeout) {
                WAIT_OBJECT_0 => {
                    check(GetExitCodeProcess(self.child.as_raw_handle(), &mut code))?;
                    Ok(Some(ExitStatus::from_raw(code)))
                }
                WAIT_TIMEOUT => Ok(None),
                _ => Err(io::Error::last_os_error()),
            }
        }
    }
    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.status(0)
    }
    pub(super) fn wait(&mut self) -> io::Result<ExitStatus> {
        self.status(INFINITE)?
            .ok_or_else(|| io::Error::other("Decoder wait failed"))
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        if !matches!(self.try_wait(), Ok(Some(_))) {
            let _ = self.kill();
            // Release the image mapping before TempDir removes the copy.
            let _ = self.status(2000);
        }
    }
}

mod launch;
fn child_files(file: &File) -> io::Result<([File; 4], File, File)> {
    let (stdin, tx) = pipe(1 << 16)?;
    // Pictures come out of this one.
    let (rx, stdout) = pipe(1 << 20)?;
    let stderr = File::options().write(true).open("NUL")?;
    let media = media_copy(file.as_raw_handle(), true)?;
    Ok(([stdin, stdout, stderr, media], tx, rx))
}
fn directory_profile(dir: &tempfile::TempDir) -> io::Result<(Profile, Sid)> {
    let name = dir
        .path()
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| io::Error::other("Invalid decoder profile name"))?;
    profile(name)
}
pub(super) fn spawn(
    switch: &str,
    memory_bytes: usize,
    file: &File,
) -> io::Result<(Process, File, File)> {
    let dir = tempfile::Builder::new()
        .prefix("BearPlayer.Decoder.")
        .rand_bytes(20)
        .tempdir()?;
    let (profile, sid) = directory_profile(&dir)?;
    let exe = stage(&dir, &sid)?;
    let job = job(memory_bytes)?;
    let (files, tx, rx) = child_files(file)?;
    let cmd = launch::Command {
        exe,
        switch,
        dir: &dir,
    };
    let child = launch::create(cmd, &sid, &job, &files)?;
    Ok((
        Process {
            child,
            job,
            _profile: profile,
            _dir: dir,
        },
        tx,
        rx,
    ))
}
#[cfg(test)]
mod tests;
