//! Native AppContainer launch, handle routing and teardown checks.
use super::*;
use std::io::{Read, Seek, Write};
use windows_sys::Win32::Security::{TOKEN_GROUPS, TokenCapabilities};

fn check_capabilities() {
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
}

fn check_limits(p: &Process, limit: usize) {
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
    assert_eq!(limits.ProcessMemoryLimit, limit);
    assert_eq!(limits.BasicLimitInformation.ActiveProcessLimit, 1);
}

#[test]
fn startup_uses_only_the_three_standard_streams() {
    let files = std::array::from_fn::<_, 4, _>(|_| tempfile::tempfile().unwrap());
    let handles = files.each_ref().map(File::as_raw_handle);
    let startup = launch::startup_info(null_mut(), &handles);
    assert_eq!(startup.StartupInfo.cb as usize, size_of::<STARTUPINFOEXW>());
    assert_eq!(startup.StartupInfo.dwFlags, STARTF_USESTDHANDLES);
    assert_eq!(startup.StartupInfo.hStdInput, handles[0]);
    assert_eq!(startup.StartupInfo.hStdOutput, handles[1]);
    assert_eq!(startup.StartupInfo.hStdError, handles[2]);
}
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

    check_capabilities();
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
    let (p, mut tx, rx) =
        spawn("--ignored --nocapture decoder_child_checks", LIMIT, &file).unwrap();
    let staged = p._dir.path().to_path_buf();
    std::fs::write(staged.join("unrelated"), b"abc").unwrap();

    check_limits(&p, LIMIT);
    tx.write_all(&[17]).unwrap();
    drop(tx);
    verify_worker(&p, rx);
    drop(p);
    assert!(!staged.exists());
}
fn verify_worker(p: &Process, mut rx: File) {
    let status = p.status(30_000).unwrap().expect("worker timed out");
    let mut output = String::new();
    rx.read_to_string(&mut output).unwrap();
    assert!(
        status.success() && output.contains("decoder isolation verified"),
        "{status}: {output}"
    );
}
