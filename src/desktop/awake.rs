// Whether the computer may turn off the screen or sleep. A video keeps the
// screen on. Music and the repair of a file only keep the computer awake, and
// a paused player asks for nothing.
use super::*;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Need {
    #[default]
    Nothing,
    System,
    Screen,
}
#[derive(Default)]
pub(super) struct Awake {
    /// What the system was told last.
    told: Option<Need>,
    #[cfg(target_os = "linux")]
    lease: Option<lease::Lease>,
}
impl Awake {
    pub fn update(&mut self, need: Need, video: &sdl2::VideoSubsystem) {
        if self.told.replace(need) == Some(need) {
            return;
        }
        if need == Need::Screen {
            video.disable_screen_saver()
        } else {
            video.enable_screen_saver()
        }
        #[cfg(windows)]
        keep(need);
        #[cfg(target_os = "linux")]
        {
            self.lease = (need == Need::System).then(lease::Lease::new).flatten()
        }
    }
}
/// SDL asks for the screen only. This replaces what it asked for, as both
/// come from the same thread.
#[cfg(windows)]
#[allow(unsafe_code, reason = "only kernel32 can tell Windows to stay awake")]
fn keep(need: Need) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }
    const CONTINUOUS: u32 = 0x8000_0000;
    let flags = match need {
        Need::Nothing => 0,
        Need::System => 1,
        Need::Screen => 1 | 2,
    };
    // SAFETY: the function takes only flags.
    unsafe { SetThreadExecutionState(CONTINUOUS | flags) };
}
/// The desktop is asked over D-Bus not to sleep by itself. It forgets that
/// when the connection ends.
#[cfg(target_os = "linux")]
mod lease {
    use std::sync::mpsc::{Receiver, Sender, channel};
    use zbus::Connection;
    pub struct Lease {
        // Dropping the sender ends the thread, and the request with it.
        _end: Sender<()>,
    }
    impl Lease {
        pub fn new() -> Option<Self> {
            std::env::var_os("DBUS_SESSION_BUS_ADDRESS")?;
            let (end, ended) = channel();
            let thread = std::thread::Builder::new().name("awake".into());
            // Services can take long to answer, so nobody waits for this.
            thread
                .spawn(move || {
                    let _ = zbus::block_on(hold(ended));
                })
                .ok()?;
            Some(Self { _end: end })
        }
    }
    async fn hold(ended: Receiver<()>) -> zbus::Result<()> {
        let bus = Connection::session().await?;
        let (name, reason) = ("Bear Player", "Playing");
        let service = "org.freedesktop.PowerManagement";
        let path = "/org/freedesktop/PowerManagement/Inhibit";
        let interface = "org.freedesktop.PowerManagement.Inhibit";
        let first = bus
            .call_method(
                Some(service),
                path,
                Some(interface),
                "Inhibit",
                &(name, reason),
            )
            .await;
        if first.is_err() {
            inhibit_gnome(&bus, name, reason).await?;
        }
        let _ = ended.recv();
        bus.graceful_shutdown().await;
        Ok(())
    }

    async fn inhibit_gnome(bus: &Connection, name: &str, reason: &str) -> zbus::Result<()> {
        // The desktop of GNOME. 4 is sleep, without the screen.
        let service = "org.gnome.SessionManager";
        let body = (name, 0u32, reason, 4u32);
        bus.call_method(
            Some(service),
            "/org/gnome/SessionManager",
            Some(service),
            "Inhibit",
            &body,
        )
        .await?;
        Ok(())
    }
}
impl Player {
    pub(super) fn need(&self) -> Need {
        match &self.media {
            Some(m) if self.playing && m.source.video => Need::Screen,
            Some(_) if self.playing => Need::System,
            _ if self.ui.mend.busy() => Need::System,
            _ => Need::Nothing,
        }
    }
}
#[cfg(test)]
pub(super) fn exercise(p: &mut Player, ctx: &sdl2::Sdl) {
    let video = ctx.video().unwrap();
    let mut awake = Awake::default();
    let film = Media::decode(b"YUV4MPEG2 W2 H2 F25:1 Cmono\nFRAME\n\x10\x10\x10\x10").unwrap();
    let mut wave = b"RIFF\x2c\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    wave.extend([128, 187, 0, 0, 0, 119, 1, 0, 2, 0, 16, 0]);
    wave.extend(b"data\x08\0\0\0\0\0\0\0\0\0\0\0");
    let music = Media::decode(&wave).unwrap();
    for (media, playing) in [
        (None, Need::Nothing),
        (Some(film), Need::Screen),
        (Some(music), Need::System),
    ] {
        p.media = media.map(|m| Playback::new(m).unwrap());
        for (on, need) in [
            (false, Need::Nothing),
            (true, playing),
            (false, Need::Nothing),
        ] {
            p.playing = on;
            assert_eq!(p.need(), need);
            awake.update(p.need(), &video);
            assert_eq!(video.is_screen_saver_enabled(), need != Need::Screen);
        }
    }
    p.media = None;
}
