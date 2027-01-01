//! Keep AppContainer attributes and child handles alive throughout process creation.
use super::native::{Sid, check, wide};
use crate::isolation::windows_env;
use std::{
    ffi::c_void,
    fs::File,
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation},
    Security::SECURITY_CAPABILITIES,
    System::{
        SystemInformation::GetSystemWindowsDirectoryW,
        Threading::{
            CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
            DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
            InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
            PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION, STARTF_USESTDHANDLES,
            STARTUPINFOEXW, STARTUPINFOW, UpdateProcThreadAttribute,
        },
    },
};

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

pub(super) fn startup_info(
    list: LPPROC_THREAD_ATTRIBUTE_LIST,
    handles: &[HANDLE; 4],
) -> STARTUPINFOEXW {
    STARTUPINFOEXW {
        StartupInfo: STARTUPINFOW {
            cb: size_of::<STARTUPINFOEXW>() as u32,
            dwFlags: STARTF_USESTDHANDLES,
            hStdInput: handles[0],
            hStdOutput: handles[1],
            hStdError: handles[2],
            ..Default::default()
        },
        lpAttributeList: list,
    }
}

struct Policy {
    caps: SECURITY_CAPABILITIES,
    opt_out: u32,
    handles: [HANDLE; 4],
    jobs: [HANDLE; 1],
}

impl Policy {
    fn inherit_streams(&self) -> io::Result<()> {
        // SAFETY: only the live child pipe ends and NUL are marked here.
        // media_copy already made the read-only input handle inheritable.
        unsafe {
            for handle in &self.handles[..3] {
                check(SetHandleInformation(
                    *handle,
                    HANDLE_FLAG_INHERIT,
                    HANDLE_FLAG_INHERIT,
                ))?;
            }
        }
        Ok(())
    }

    // Keep the four buffers at stable addresses through attribute list cleanup.
    fn startup(&self, attributes: &mut Attributes) -> io::Result<STARTUPINFOEXW> {
        let list = attributes.0.as_mut_ptr().cast();
        for (key, ptr, len) in [
            field(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &self.caps),
            field(
                PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
                &self.opt_out,
            ),
            field(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &self.handles),
            field(PROC_THREAD_ATTRIBUTE_JOB_LIST, &self.jobs),
        ] {
            // SAFETY: each pointer and length describes a field of this
            // policy, borrowed by create() until after attributes are dropped.
            unsafe {
                check(UpdateProcThreadAttribute(
                    list,
                    0,
                    key,
                    ptr,
                    len,
                    null_mut(),
                    null(),
                ))?
            }
        }
        Ok(startup_info(list, &self.handles))
    }

    fn create(
        &self,
        exe: &[u16],
        line: &mut [u16],
        env: &[u16],
        cwd: &[u16],
    ) -> io::Result<OwnedHandle> {
        let mut attributes = Attributes::new(4)?;
        let mut info = PROCESS_INFORMATION::default();
        self.inherit_streams()?;
        let startup = self.startup(&mut attributes)?;
        // SAFETY: the policy and all handles remain live until the attribute list
        // drops. The paths, command line and environment are NUL terminated.
        unsafe {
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
            Ok(OwnedHandle::from_raw_handle(info.hProcess))
        }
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
    windows_env::block(handle, &local, &root[..n])
}

pub(super) struct Command<'a> {
    pub exe: Vec<u16>,
    pub switch: &'a str,
    pub dir: &'a tempfile::TempDir,
}

pub(super) fn create(
    cmd: Command<'_>,
    sid: &Sid,
    job: &OwnedHandle,
    files: &[File; 4],
) -> io::Result<OwnedHandle> {
    let env = environment(&files[3])?;
    let policy = Policy {
        caps: SECURITY_CAPABILITIES {
            AppContainerSid: sid.0,
            ..Default::default()
        },
        // Opt out of ALL APPLICATION PACKAGES and assign the job atomically
        // so that the least-privilege container and limits apply from startup.
        opt_out: 1,
        handles: files.each_ref().map(File::as_raw_handle),
        jobs: [job.as_raw_handle()],
    };
    let cwd = wide(cmd.dir.path().join("code"));
    let mut line = wide(format!("bear-player.exe {}", cmd.switch));
    policy.create(&cmd.exe, &mut line, &env, &cwd)
}

/// Describe one live attribute value without copying its backing buffer.
fn field<T>(key: u32, value: &T) -> (usize, *const c_void, usize) {
    (
        key as usize,
        std::ptr::from_ref(value).cast(),
        size_of_val(value),
    )
}
