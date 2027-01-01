//! Linux decoder process. The player opens a regular file and passes it as fd 3.
//! Set up the worker before starting threads or reading any media. No pathname
//! needs to be opened after this point, even on a kernel without Landlock.
#![allow(unsafe_code)]

use std::{
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    process::Command,
};

const INPUT: libc::c_int = 3;

fn check_input(file: &File) -> io::Result<()> {
    // SAFETY: the file owns a live descriptor. F_GETFL takes no extra argument.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    if flags & (libc::O_ACCMODE | libc::O_PATH) != libc::O_RDONLY || !file.metadata()?.is_file() {
        return Err(io::Error::other("Expected a read-only regular file"));
    }
    Ok(())
}

pub(super) fn inherit(command: &mut Command, input: &File) -> io::Result<()> {
    check_input(input)?;
    let copy = input.try_clone()?;
    // Avoid glibc reserving a large arena per picture thread under RLIMIT_AS.
    command.env("MALLOC_ARENA_MAX", "2");
    // SAFETY: the closure owns the descriptor until exec. Only async-signal-safe
    // operations are performed between fork and exec, without heap allocation.
    unsafe {
        command.pre_exec(move || {
            let fd = copy.as_raw_fd();
            let result = if fd == INPUT {
                libc::fcntl(INPUT, libc::F_SETFD, 0)
            } else {
                libc::dup2(fd, INPUT)
            };
            if result < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(())
}

/// Pictures take fewer turns between the processes through a larger pipe.
/// Without one they only take longer.
pub(super) fn enlarge(pipe: &impl AsRawFd) {
    // SAFETY: the descriptor is live and the argument is an integer.
    unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETPIPE_SZ, 1 << 20) };
}

/// First action in the freshly exec'd worker, before any other file opens.
/// Keep only the stdio pipes, null stderr and the selected media descriptor.
pub(super) fn close_inherited() -> io::Result<()> {
    // SAFETY: startup owns the inherited descriptors and no other Rust objects
    // or threads own descriptors above INPUT. No user pointers are passed.
    if unsafe { libc::syscall(libc::SYS_close_range, 4u32, u32::MAX, 0u32) } == 0 {
        return Ok(());
    }
    // Linux before 5.9. Finish enumeration before closing any descriptor.
    let mut descriptors = Vec::new();
    for entry in std::fs::read_dir("/proc/self/fd")? {
        let fd = entry?
            .file_name()
            .to_string_lossy()
            .parse::<i32>()
            .map_err(io::Error::other)?;
        if fd > INPUT {
            descriptors.push(fd);
        }
    }
    for fd in descriptors {
        // SAFETY: same startup invariant. The directory's own fd has already closed.
        if unsafe { libc::close(fd) } < 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(libc::EBADF) {
                return Err(e);
            }
        }
    }
    Ok(())
}

pub(super) fn input() -> io::Result<File> {
    // SAFETY: duplicate the inherited descriptor first. This gives us a new,
    // uniquely owned File even if fd 3 was missing or the call is repeated.
    let fd = unsafe { libc::fcntl(INPUT, libc::F_DUPFD_CLOEXEC, INPUT + 1) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fcntl succeeded and the raw inherited fd is no longer needed.
    let file = unsafe {
        libc::close(INPUT);
        File::from_raw_fd(fd)
    };
    check_input(&file)?;
    Ok(file)
}

#[cfg(not(all(
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
pub(super) fn restrict(_: usize) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "This Linux architecture has no Bear Player decoder sandbox",
    ))
}

#[cfg(all(
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub(super) fn restrict(memory_bytes: usize) -> io::Result<()> {
    policy::install(memory_bytes)
}

#[cfg(all(
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod policy {
    use libc::*;
    use std::{
        io,
        mem::offset_of,
        os::fd::{FromRawFd, OwnedFd},
    };

    // AUDIT_ARCH_* identifiers from linux/audit.h.
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000_003e;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc000_00b7;
    const DENY: u32 = SECCOMP_RET_ERRNO | EPERM as u32;

    fn op(code: u32, k: u32) -> sock_filter {
        sock_filter {
            code: code as u16,
            jt: 0,
            jf: 0,
            k,
        }
    }
    fn load(offset: usize) -> sock_filter {
        op(BPF_LD | BPF_W | BPF_ABS, offset as u32)
    }
    fn equals(k: u32, yes: u8, no: u8) -> sock_filter {
        sock_filter {
            jt: yes,
            jf: no,
            ..op(BPF_JMP | BPF_JEQ | BPF_K, k)
        }
    }
    fn ret(value: u32) -> sock_filter {
        op(BPF_RET | BPF_K, value)
    }

    /// Match a syscall, then allow only certain values of one 32-bit argument.
    /// All the arguments inspected here are integer flags or command numbers.
    fn conditional(
        code: &mut Vec<sock_filter>,
        nr: c_long,
        (arg, mask): (usize, u32),
        values: &[u32],
    ) {
        let skip = u8::try_from(3 + 2 * values.len()).unwrap();
        code.push(equals(nr as u32, 0, skip));
        code.push(load(offset_of!(seccomp_data, args) + arg * 8));
        code.push(op(BPF_ALU | BPF_AND | BPF_K, mask));
        for &value in values {
            code.extend([equals(value, 0, 1), ret(SECCOMP_RET_ALLOW)]);
        }
        code.push(ret(DENY));
    }

    // Unknown system calls, including alternate ABIs, are denied. This
    // also rules out opening files, sockets, process creation and exec.
    const UNCONDITIONAL: &[c_long] = &[
        SYS_read,
        SYS_readv,
        SYS_pread64,
        SYS_preadv,
        SYS_lseek,
        SYS_fstat,
        SYS_write,
        SYS_writev,
        SYS_close,
        SYS_brk,
        SYS_munmap,
        SYS_mremap,
        SYS_madvise,
        SYS_clock_gettime,
        SYS_clock_nanosleep,
        SYS_nanosleep,
        SYS_gettimeofday,
        SYS_getpid,
        SYS_gettid,
        SYS_sched_getaffinity,
        SYS_sched_yield,
        SYS_futex,
        SYS_set_robust_list,
        SYS_rseq,
        SYS_getrandom,
        SYS_rt_sigaction,
        SYS_rt_sigprocmask,
        SYS_rt_sigreturn,
        SYS_sigaltstack,
        SYS_restart_syscall,
        SYS_exit,
        SYS_exit_group,
    ];
    fn thread_rules(code: &mut Vec<sock_filter>) {
        // pthread_create falls back to clone when clone3 is unavailable.
        // Only clone exposes its thread flags in a filterable argument.
        code.extend([
            equals(SYS_clone3 as u32, 0, 1),
            ret(SECCOMP_RET_ERRNO | ENOSYS as u32),
        ]);
        let required = CLONE_THREAD | CLONE_VM | CLONE_SIGHAND | CLONE_FILES;
        let optional = CLONE_FS
            | CLONE_SYSVSEM
            | CLONE_SETTLS
            | CLONE_PARENT_SETTID
            | CLONE_CHILD_CLEARTID
            | CLONE_CHILD_SETTID;
        conditional(code, SYS_clone, (0, !optional as u32), &[required as u32]);
    }
    fn descriptor_rules(code: &mut Vec<sock_filter>) {
        conditional(
            code,
            SYS_prctl,
            (0, u32::MAX),
            &[PR_SET_NAME as u32, PR_GET_NAME as u32],
        );
        conditional(
            code,
            SYS_fcntl,
            (1, u32::MAX),
            &[F_DUPFD_CLOEXEC as u32, F_GETFD as u32, F_GETFL as u32],
        );
        // File::metadata can use either statx or newfstatat on a descriptor.
        for (nr, arg) in [(SYS_statx, 2), (SYS_newfstatat, 3)] {
            conditional(
                code,
                nr,
                (arg, AT_EMPTY_PATH as u32),
                &[AT_EMPTY_PATH as u32],
            );
        }
    }
    fn rules() -> Vec<sock_filter> {
        let mut code = vec![
            load(offset_of!(seccomp_data, arch)),
            equals(ARCH, 1, 0),
            ret(SECCOMP_RET_KILL_PROCESS),
            load(offset_of!(seccomp_data, nr)),
        ];
        for &nr in UNCONDITIONAL {
            code.extend([equals(nr as u32, 0, 1), ret(SECCOMP_RET_ALLOW)]);
        }
        thread_rules(&mut code);
        descriptor_rules(&mut code);
        for nr in [SYS_mmap, SYS_mprotect] {
            conditional(&mut code, nr, (2, PROT_EXEC as u32), &[0]);
        }
        code.push(ret(DENY));
        code
    }

    /// Additional filesystem confinement on kernels supporting Landlock.
    /// Even without it, the mandatory allowlist admits no open or path writes.
    fn landlock() -> io::Result<()> {
        // Version 1 ruleset covers all 13 original filesystem rights.
        let rights = (1u64 << 13) - 1;
        // SAFETY: a v1 ruleset is exactly one u64. The pointer remains live
        // throughout the call, and successful creation returns a fresh fd.
        let fd = unsafe { syscall(SYS_landlock_create_ruleset, &rights, size_of::<u64>(), 0u32) };
        if fd < 0 {
            let e = io::Error::last_os_error();
            return match e.raw_os_error() {
                Some(ENOSYS | EOPNOTSUPP | EPERM | EACCES) => Ok(()),
                _ => Err(e),
            };
        }
        // SAFETY: creation succeeded, and ownership is retained until return.
        let _ruleset = unsafe { OwnedFd::from_raw_fd(fd as i32) };
        // SAFETY: valid ruleset descriptor, no pointers.
        if unsafe { syscall(SYS_landlock_restrict_self, fd, 0u32) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn install_limits(memory_bytes: usize) -> io::Result<()> {
        let mut ceiling = rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: all rlimit pointers refer to initialized structures and
        // both prctls take integer arguments only. Keep stricter parent limits.
        unsafe {
            if getrlimit(RLIMIT_AS, &mut ceiling) != 0 {
                return Err(io::Error::last_os_error());
            }
            ceiling.rlim_cur = ceiling.rlim_cur.min(memory_bytes as rlim_t);
            ceiling.rlim_max = ceiling.rlim_cur;
            if setrlimit(RLIMIT_AS, &ceiling) != 0
                || prctl(PR_SET_DUMPABLE, 0usize, 0usize, 0usize, 0usize) != 0
                || prctl(PR_SET_NO_NEW_PRIVS, 1usize, 0usize, 0usize, 0usize) != 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
    pub(super) fn install(memory_bytes: usize) -> io::Result<()> {
        install_limits(memory_bytes)?;
        landlock()?;
        let mut code = rules();
        let filter = sock_fprog {
            len: code.len().try_into().unwrap(),
            filter: code.as_mut_ptr(),
        };
        // SAFETY: the kernel copies the filter before returning. This is a
        // single-threaded worker startup. Future threads inherit the filter.
        if unsafe { prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &filter, 0usize, 0usize) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(all(
    test,
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod tests {
    use super::*;
    use std::io::{Read, Seek};

    fn check_limit() {
        // A reservation the size of the limit cannot fit alongside the
        // worker's existing address space. No physical memory is touched.
        // SAFETY: anonymous private mapping with no fixed address.
        let reserved = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                MEMORY,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        assert_eq!(reserved, libc::MAP_FAILED);
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(libc::ENOMEM)
        );
    }
    fn check_child(path: std::path::PathBuf) {
        close_inherited().unwrap();
        let file = input().unwrap();

        restrict(MEMORY).unwrap();
        assert_eq!(
            File::open(&path).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            std::net::UdpSocket::bind("127.0.0.1:0").unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(file.metadata().unwrap().is_file());
        let mut reader = file.try_clone().unwrap();
        std::thread::spawn(move || {
            assert!(File::open(path).is_err());
            reader.rewind().unwrap();
            let mut magic = [0; 4];
            reader.read_exact(&mut magic).unwrap();
            assert_eq!(&magic, b"\x7fELF");
        })
        .join()
        .unwrap();

        check_limit();
    }
    const MEMORY: usize = 1024 * 1024 * 1024;
    #[test]
    fn only_the_supplied_file_and_threads_survive() {
        // Never apply irreversible process restrictions to the test runner.
        const CHILD: &str = "BEAR_PLAYER_LINUX_SANDBOX_TEST";
        let path = std::env::current_exe().unwrap();
        if std::env::var_os(CHILD).is_none() {
            let mut command = Command::new(&path);
            command
                .args(["only_the_supplied_file_and_threads_survive", "--nocapture"])
                .env(CHILD, "1");
            inherit(&mut command, &File::open(path).unwrap()).unwrap();
            let output = command.output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains("worker checked"));
            return;
        }

        check_child(path);
        println!("worker checked");
    }
}
