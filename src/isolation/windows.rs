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

const INPUT: &str = "BEAR_DECODER_INPUT";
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
    let n = std::env::var(INPUT)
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

/// The installed app may live under the user's private AppData. Give the
/// decoder read/execute access to a disposable copy, never to the installed
/// directory, a downloads folder, or the user's library.
fn stage(dir: &tempfile::TempDir, sid: &Sid) -> io::Result<Vec<u16>> {
    let folder = dir.path().join("code");
    let path = wide(&folder);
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
    let exe = folder.join("bear-player.exe");
    let mut destination = File::create_new(&exe)?;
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
    // Do not copy PATH, credentials, user preferences or other parent variables.
    let mut env: Vec<_> = format!("{INPUT}={}\0SystemRoot=", media.as_raw_handle() as usize)
        .encode_utf16()
        .collect();
    env.extend_from_slice(&root[..n]);
    env.extend([0, 0]);
    Ok(env)
}

struct Attributes(Vec<usize>);
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the buffer is an initialized attribute list, never resized.
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) };
    }
}
impl Attributes {
    fn new(n: u32) -> io::Result<Self> {
        let mut bytes = 0;
        // SAFETY: first ask for the required size, then give Windows an
        // aligned allocation at least that large. The list owns no inputs.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), n, 0, &mut bytes);
            if bytes == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut data = vec![0usize; bytes.div_ceil(size_of::<usize>())];
            check(InitializeProcThreadAttributeList(
                data.as_mut_ptr().cast(),
                n,
                0,
                &mut bytes,
            ))?;
            Ok(Self(data))
        }
    }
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

pub(super) fn spawn(
    switch: &str,
    memory_bytes: usize,
    file: &File,
) -> io::Result<(Process, File, File)> {
    let dir = tempfile::Builder::new()
        .prefix("BearPlayer.Decoder.")
        .rand_bytes(20)
        .tempdir()?;
    let name = dir
        .path()
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| io::Error::other("Invalid decoder profile name"))?;
    let (profile, sid) = profile(name)?;
    let exe = stage(&dir, &sid)?;
    let mut line = wide(format!("bear-player.exe {switch}"));
    let job = job(memory_bytes)?;
    let (stdin, tx) = pipe(1 << 16)?;
    // Pictures come out of this one.
    let (rx, stdout) = pipe(1 << 20)?;
    let stderr = File::options().write(true).open("NUL")?;
    let media = media_copy(file.as_raw_handle(), true)?;
    let env = environment(&media)?;
    let caps = SECURITY_CAPABILITIES {
        AppContainerSid: sid.0,
        ..Default::default()
    };
    let handles = [
        stdin.as_raw_handle(),
        stdout.as_raw_handle(),
        stderr.as_raw_handle(),
        media.as_raw_handle(),
    ];
    let jobs = [job.as_raw_handle()];
    // PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT makes this an LPAC.
    // Assign the job atomically so even startup runs within its limits.
    let opt_out = 1u32;
    let mut attributes = Attributes::new(4)?;
    let list = attributes.0.as_mut_ptr().cast();
    let mut info = PROCESS_INFORMATION::default();
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = handles[0];
    startup.StartupInfo.hStdOutput = handles[1];
    startup.StartupInfo.hStdError = handles[2];
    startup.lpAttributeList = list;
    // SAFETY: every attribute points to its matching live value through
    // CreateProcessW and attribute cleanup. Only child pipe ends, NUL and
    // the read-only media handle are inheritable. The job cannot be inherited.
    unsafe {
        for handle in &handles[..3] {
            check(SetHandleInformation(
                *handle,
                HANDLE_FLAG_INHERIT,
                HANDLE_FLAG_INHERIT,
            ))?;
        }
        for (key, value, len) in [
            (
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
                (&raw const caps).cast::<c_void>(),
                size_of_val(&caps),
            ),
            (
                PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
                (&raw const opt_out).cast(),
                size_of_val(&opt_out),
            ),
            (
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                handles.as_ptr().cast(),
                size_of_val(&handles),
            ),
            (
                PROC_THREAD_ATTRIBUTE_JOB_LIST,
                jobs.as_ptr().cast(),
                size_of_val(&jobs),
            ),
        ] {
            check(UpdateProcThreadAttribute(
                list,
                0,
                key as usize,
                value,
                len,
                null_mut(),
                null(),
            ))?;
        }
        // The executable path is supplied separately from the private switch.
        // No shell, user strings, current working folder or parent environment.
        let cwd = wide(dir.path().join("code"));
        check(CreateProcessW(
            exe.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            env.as_ptr().cast(),
            cwd.as_ptr(),
            &startup.StartupInfo,
            &mut info,
        ))?;
        drop(OwnedHandle::from_raw_handle(info.hThread));
        let child = OwnedHandle::from_raw_handle(info.hProcess);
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Seek, Write};
    use windows_sys::Win32::Security::{TOKEN_GROUPS, TokenCapabilities};

    // Reuse this test executable, with the same startup path as the worker.
    // Child-only to keep the ordinary test runner outside the sandbox.
    #[test]
    #[ignore = "launched by windows_decoder_isolation"]
    fn decoder_child_checks() {
        let mut start = [0u8; 1];
        io::stdin().read_exact(&mut start).unwrap();
        assert_eq!(start[0], 17);
        let mut media = input().unwrap();
        assert!(input().is_err());
        let mut bytes = [0; 3];
        media.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"abc");
        assert!(media.write_all(b"d").is_err());

        let folder = std::env::current_exe().unwrap();
        let folder = folder.parent().unwrap();
        assert!(File::open(folder.parent().unwrap().join("unrelated")).is_err());
        assert!(File::create_new(folder.join("unwanted")).is_err());

        let token = current_token().unwrap();
        let mut caps = TOKEN_GROUPS::default();
        let mut len = 0;
        // SAFETY: no capabilities should have been issued. The API fails
        // if a nonempty array cannot fit in the supplied output buffer.
        unsafe {
            check(GetTokenInformation(
                token.as_raw_handle(),
                TokenCapabilities,
                (&raw mut caps).cast(),
                size_of_val(&caps) as u32,
                &mut len,
            ))
            .unwrap();
        }
        assert_eq!(caps.GroupCount, 0);
        println!("decoder isolation verified");
    }

    #[test]
    fn windows_decoder_isolation() {
        // Wine is used for cross-platform unit tests, but cannot provide
        // a native Windows AppContainer. Exercise this on Windows runners.
        if ["WINEPREFIX", "WINELOADERNOEXEC"]
            .iter()
            .any(|v| std::env::var_os(v).is_some())
        {
            eprintln!("AppContainer test requires native Windows");
            return;
        }
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"abc").unwrap();
        file.rewind().unwrap();
        const LIMIT: usize = 512 << 20;
        let (p, mut tx, mut rx) =
            spawn("--ignored --nocapture decoder_child_checks", LIMIT, &file).unwrap();
        let staged = p._dir.path().to_path_buf();
        std::fs::write(staged.join("unrelated"), b"abc").unwrap();

        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // SAFETY: matching query class and output buffer. The parent owns the job.
        unsafe {
            check(QueryInformationJobObject(
                p.job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw mut limits).cast(),
                size_of_val(&limits) as u32,
                null_mut(),
            ))
            .unwrap();
        }
        assert_eq!(limits.ProcessMemoryLimit, LIMIT);
        assert_eq!(limits.BasicLimitInformation.ActiveProcessLimit, 1);
        tx.write_all(&[17]).unwrap();
        drop(tx);
        let status = p.status(30_000).unwrap().expect("worker timed out");
        let mut output = String::new();
        rx.read_to_string(&mut output).unwrap();
        assert!(
            status.success() && output.contains("decoder isolation verified"),
            "{status}: {output}"
        );
        drop(p);
        assert!(!staged.exists());
    }
}
