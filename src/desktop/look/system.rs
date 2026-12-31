//! Keep platform queries off the presentation and input threads.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

static LIGHT: AtomicBool = AtomicBool::new(false);
static REDUCED: AtomicBool = AtomicBool::new(false);

pub(super) fn light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

pub(in crate::desktop) fn reduced_motion() -> bool {
    REDUCED.load(Ordering::Relaxed)
}

/// Dropping the sender at window close wakes and stops the observer.
pub(in crate::desktop) fn observe() -> Option<Sender<()>> {
    let (stop, signal) = channel();
    std::thread::Builder::new()
        .name("system appearance".into())
        .spawn(move || {
            loop {
                let (light, reduced) = read();
                if let Some(value) = light {
                    LIGHT.store(value, Ordering::Relaxed);
                }
                if let Some(value) = reduced {
                    REDUCED.store(value, Ordering::Relaxed);
                }
                if !matches!(
                    signal.recv_timeout(Duration::from_secs(5)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    break;
                }
            }
        })
        .ok()?;
    Some(stop)
}

#[cfg(target_os = "linux")]
fn read() -> (Option<bool>, Option<bool>) {
    use std::process::Command;
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        return (None, None);
    }
    let setting = |key: &str| {
        let value = Command::new("/usr/bin/gsettings")
            .args(["get", "org.gnome.desktop.interface", key])
            .output()
            .ok()?;
        value.status.success().then(|| value.stdout)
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

#[cfg(windows)]
fn read() -> (Option<bool>, Option<bool>) {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    // Query just the current user's preferences, without a console window.
    let setting = |path: &str, key: &str| {
        let root = std::env::var_os("SystemRoot")?;
        let cmd = std::path::Path::new(&root).join("System32/reg.exe");
        let value = Command::new(cmd)
            .creation_flags(0x0800_0000)
            .args(["query", path, "/v", key])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&value.stdout);
        let word = text.split_whitespace().last()?;
        value
            .status
            .success()
            .then_some(word == "0x1" || word == "1")
    };
    let theme = concat!(
        r"HKCU\Software\Microsoft\Windows\CurrentVersion",
        r"\Themes\Personalize"
    );
    let metrics = r"HKCU\Control Panel\Desktop\WindowMetrics";
    (
        setting(theme, "AppsUseLightTheme"),
        setting(metrics, "MinAnimate").map(|on| !on),
    )
}

#[cfg(not(any(windows, target_os = "linux")))]
fn read() -> (Option<bool>, Option<bool>) {
    (None, None)
}
