//! Local file playback. The child owns the parser and codec state. It can
//! only reply to a request with bounded presentation data. The parent owns
//! all paths, URLs, SDL devices and the queue. Never retry a failed child
//! with an in-process decoder.
mod frames;
mod parent;
mod photo;
mod pixels;
mod wire;
mod worker;

pub(super) use parent::load;
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use worker::serve_inner;

// A menu decision supersedes a legacy compatibility launch. Nothing
// here can grant access to other decoder jobs or change a future launch.
static RESTRICT: AtomicBool = AtomicBool::new(false);

pub(crate) fn restrict() {
    RESTRICT.store(true, Ordering::Release);
}

pub(crate) fn local_file(path: &Path) -> bool {
    let name = path.to_string_lossy();
    !name.contains("://")
        && !name.starts_with("//")
        && !name.starts_with(r"\\")
        && !bear_player::network::remote(path)
}

pub(crate) fn required(hardware: bool) -> bool {
    crate::antivirus::enabled() || (!hardware && enabled())
}

pub(crate) fn enabled() -> bool {
    // A Rust unit-test harness has no application main. Integration runs
    // supply the real binary. Installed binaries ignore that test variable.
    #[cfg(test)]
    if std::env::var_os("BEAR_TEST_WORKER").is_none() {
        return false;
    }
    crate::antivirus::enabled()
        || RESTRICT.load(Ordering::Acquire)
        || !std::env::args_os().any(|s| s == "--compatibility")
}

pub(crate) fn serve(
    file: fs::File,
    mut input: impl Read,
    mut out: impl Write,
) -> Result<(), String> {
    serve_inner(file, &mut input, &mut out).map_err(|e| e.to_string())
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../tests/fixtures/mod.rs"]
mod fixtures;
#[cfg(all(test, target_os = "linux"))]
mod part_tests;
#[cfg(all(test, target_os = "linux"))]
mod process_tests;
#[cfg(all(test, target_os = "linux"))]
mod speed_tests;
#[cfg(test)]
mod tests;
