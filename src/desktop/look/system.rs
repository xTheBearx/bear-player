//! Cache the system appearance and poll for changes off the SDL thread.
#[cfg(windows)]
use super::windows::read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::time::Duration;

static LIGHT: AtomicBool = AtomicBool::new(false);
static REDUCED: AtomicBool = AtomicBool::new(false);

pub(super) fn light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

pub(in crate::desktop) fn reduced_motion() -> bool {
    REDUCED.load(Ordering::Relaxed)
}

fn update(flag: &AtomicBool, next: Option<bool>) -> bool {
    next.is_some_and(|value| flag.swap(value, Ordering::Relaxed) != value)
}

fn refresh() {
    #[cfg(windows)]
    let contrast = super::windows::high_contrast();
    let (light, reduced) = read();
    let palette_changed = update(&LIGHT, light);
    let motion_changed = update(&REDUCED, reduced);
    #[cfg(windows)]
    let palette_changed = palette_changed || contrast != super::windows::high_contrast();
    if palette_changed || motion_changed {
        crate::wake::changed();
    }
}

/// Dropping the sender at window close wakes and stops the observer.
pub(in crate::desktop) fn observe() -> Option<SyncSender<()>> {
    #[cfg(target_os = "linux")]
    std::env::var_os("DBUS_SESSION_BUS_ADDRESS")?;
    // Seed Follow system before the first show without spawning reg.exe.
    #[cfg(windows)]
    refresh();
    let (wake, signal) = sync_channel(1);
    std::thread::Builder::new()
        .name("system appearance".into())
        .spawn(move || {
            #[cfg(not(windows))]
            refresh();
            // Notifications wake us immediately. Keep polling in case a
            // desktop doesn't broadcast a change or the tray is unavailable.
            while signal.recv_timeout(Duration::from_secs(5)) != Err(RecvTimeoutError::Disconnected)
            {
                refresh();
            }
        })
        .ok()?;
    Some(wake)
}

#[cfg(target_os = "linux")]
fn read() -> (Option<bool>, Option<bool>) {
    let setting = |key: &str| {
        let value = bear_player::system::program("/usr/bin/gsettings")
            .args(["get", "org.gnome.desktop.interface", key])
            .output()
            .ok()?;
        value.status.success().then_some(value.stdout)
    };
    let light = zbus::block_on(portal()).or_else(|| {
        let scheme = setting("color-scheme")?;
        Some(scheme.starts_with(b"'prefer-light'"))
    });
    let reduced = setting("enable-animations").map(|b| b.starts_with(b"false"));
    (light, reduced)
}

#[cfg(target_os = "linux")]
async fn portal() -> Option<bool> {
    use zbus::{Connection, OwnedVariant};
    let bus = Connection::session().await.ok()?;
    let reply = bus
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            "ReadOne",
            &("org.freedesktop.appearance", "color-scheme"),
        )
        .await
        .ok()?;
    let value: OwnedVariant = reply.body().deserialize().ok()?;
    match u32::try_from(value).ok()? {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn read() -> (Option<bool>, Option<bool>) {
    (None, None)
}

#[test]
fn missing_and_unchanged_settings_do_not_request_redraws() {
    let setting = AtomicBool::new(false);
    assert!(!update(&setting, Some(false)));
    assert!(update(&setting, Some(true)));
    assert!(!update(&setting, None));
    assert!(!update(&setting, Some(true)));
    assert!(update(&setting, Some(false)));
}
