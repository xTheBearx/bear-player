//! Drive the real SDL loop with a quiet window, input, resets and decoded video.

use super::*;
use sdl2::{event::WindowEvent, mouse::MouseState};

#[test]
fn quiet_windows_respond_to_input_display_changes_and_playback() {
    // SDL permits a single event pump. Keep the transport test independent.
    let dir = tempfile::tempdir().unwrap();
    let name = "desktop::events::driver::redraw_tests::dummy_window";
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--ignored", "--nocapture"])
        .env("SDL_AUDIODRIVER", "dummy")
        .env("SDL_VIDEODRIVER", "dummy")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .env("BEAR_REDRAW_TEST", dir.path())
        .status()
        .unwrap();
    assert!(result.success());
    assert!(dir.path().join("tested").exists());
}

#[test]
#[ignore = "runs in a dedicated SDL process"]
fn dummy_window() {
    let Some(dir) = std::env::var_os("BEAR_REDRAW_TEST") else {
        return;
    };
    let ctx = sdl2::init().unwrap();
    let window = ctx
        .video()
        .unwrap()
        .window("Redraw", 900, 520)
        .hidden()
        .build()
        .unwrap();
    let mut c = window.into_canvas().software().build().unwrap();
    let creator = c.texture_creator();
    let p = Player::idle(output::Output::start(&ctx));
    let mut driver = Driver::new(ctx, &creator, true, &mut c).unwrap();
    // Discard device and window creation events before the first presentation.
    driver.events.poll_iter().for_each(drop);
    driver.timing.activity = Instant::now() - Duration::from_secs(3);
    let font = ui_type::regular().unwrap();
    let mut test = Window { driver, c, p, font };
    test.step(true);
    test.step(false);
    test.wake_order();
    test.window_events();
    test.input_and_timers();
    test.playback();
    fs::write(PathBuf::from(dir).join("tested"), "").unwrap();
}

struct Window<'a> {
    driver: Driver<'a>,
    c: Canvas,
    p: Player,
    font: Font,
}

impl Window<'_> {
    #[track_caller]
    fn step(&mut self, paints: bool) {
        let before = self.driver.presentations;
        assert!(
            self.driver
                .step(&mut self.p, &mut self.c, &self.font)
                .unwrap()
        );
        assert_eq!(self.driver.presentations - before, usize::from(paints));
    }

    #[track_caller]
    fn enqueue(&mut self, event: Event) {
        self.driver.ctx.event().unwrap().push_event(event).unwrap();
        // Input is polled after the draw decision. Only the next pass paints.
        self.step(false);
        self.step(true);
    }

    fn wake_order(&mut self) {
        let events = self.driver.ctx.event().unwrap();
        for x in [12, 23] {
            events
                .push_event(Event::Window {
                    timestamp: 0,
                    window_id: self.c.window().id(),
                    win_event: WindowEvent::Moved(x, 0),
                })
                .unwrap();
        }
        let wait = pacing::budget(&self.p, true);
        assert!(wait >= Duration::from_millis(80));
        let batch = modal::collect(&mut self.driver.events, wait, &mut || {});
        let moves: Vec<_> = batch
            .iter()
            .filter_map(|event| match event {
                Event::Window {
                    win_event: WindowEvent::Moved(x, _),
                    ..
                } => Some(*x),
                _ => None,
            })
            .collect();
        assert_eq!(moves, [12, 23]);
    }

    fn window_events(&mut self) {
        for win_event in [
            WindowEvent::Exposed,
            WindowEvent::Resized(940, 540),
            WindowEvent::FocusLost,
            WindowEvent::FocusGained,
        ] {
            self.enqueue(Event::Window {
                timestamp: 0,
                window_id: self.c.window().id(),
                win_event,
            });
        }
        // SDL cannot enqueue these two events through push_event.
        for event in [
            Event::RenderTargetsReset { timestamp: 0 },
            Event::RenderDeviceReset { timestamp: 0 },
        ] {
            self.step(false);
            let events = vec![event];
            assert!(
                self.driver
                    .pump(&mut self.p, &mut self.c, events, false)
                    .unwrap()
            );
            assert!(self.p.ui.buttons.is_empty());
            self.step(true);
            assert!(!self.p.ui.buttons.is_empty());
        }
    }

    fn input_and_timers(&mut self) {
        self.enqueue(Event::MouseMotion {
            timestamp: 0,
            window_id: self.c.window().id(),
            which: 0,
            mousestate: MouseState::from_sdl_state(0),
            x: 130,
            y: 150,
            xrel: 1,
            yrel: 1,
        });
        assert_eq!(self.p.ui.mouse, (130, 150));
        self.driver.timing.activity = Instant::now() - Duration::from_secs(3);
        self.step(false);
        self.p.watch_volume(true);
        self.step(true);
        self.p.ui.loud = Some(Instant::now() - Duration::from_secs(2));
        self.step(true);
        self.step(false);
    }

    fn playback(&mut self) {
        let clip = b"YUV4MPEG2 W2 H1 Cmono F1:1\nFRAME\n\x10\xebFRAME\n\xeb\x10FRAME\n\x80\x80";
        self.p.list.push("redraw.y4m".into());
        self.p.media = Media::decode(clip).map(|m| Playback::new(m).unwrap());
        self.p.key(K::Space);
        self.p.wait_ready();
        self.step(true);
        assert_eq!(self.shown(), Some(0));
        let start = Instant::now();
        while self.p.media.as_ref().unwrap().buffered() == 0 {
            assert!(start.elapsed() < Duration::from_secs(5));
            self.p.wait_ready();
            std::thread::yield_now();
        }
        self.check_retained_controls();
        assert_eq!(self.shown(), Some(1));
        self.step(true);
        self.p.key(K::Space);
        self.step(true);
        assert!(!self.p.playing);
        self.step(false);
        self.p.seek(2.);
        self.p.wait_ready();
        self.step(true);
        assert_eq!(self.shown(), Some(2));
        self.step(false);
    }

    fn check_retained_controls(&mut self) {
        use sdl2::pixels::PixelFormatEnum::RGB24;
        let header = sdl2::rect::Rect::new(0, 0, 900, 54);
        let film = self.p.ui.film.unwrap();
        let controls = self.c.read_pixels(header, RGB24).unwrap();
        let previous = self.c.read_pixels(film, RGB24).unwrap();
        let targets = self.p.ui.buttons.len();
        assert!(targets > 0);
        self.p.go_on(1.);
        assert!(self.partial());
        assert_eq!(targets, self.p.ui.buttons.len());
        assert!(controls == self.c.read_pixels(header, RGB24).unwrap());
        assert!(previous != self.c.read_pixels(film, RGB24).unwrap());
        self.check_cinema_overlay();
        self.p.ui.film = None;
        assert!(!self.partial());
    }

    fn check_cinema_overlay(&mut self) {
        let old = (self.p.ui.layout, self.p.ui.collapsed);
        self.p.ui.layout = Layout::Cinema;
        self.p.ui.collapsed = false;
        view::present(
            &mut self.driver.surface,
            &mut self.c,
            &self.font,
            &mut self.p,
        )
        .unwrap();
        assert!(!self.partial());
        (self.p.ui.layout, self.p.ui.collapsed) = old;
    }

    fn partial(&mut self) -> bool {
        view::picture_only(
            &mut self.driver.surface,
            (&mut self.c, &self.font),
            &mut self.p,
            &self.driver.events,
        )
        .unwrap()
    }

    fn shown(&self) -> Option<usize> {
        self.p.media.as_ref().unwrap().output.shown
    }
}
