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

fn refresh() {
    let (light, reduced) = read();
    if let Some(value) = light {
        LIGHT.store(value, Ordering::Relaxed);
    }
    if let Some(value) = reduced {
        REDUCED.store(value, Ordering::Relaxed);
    }
}

/// Dropping the sender at window close wakes and stops the observer.
pub(in crate::desktop) fn observe() -> Option<SyncSender<()>> {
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
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        return (None, None);
    }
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
