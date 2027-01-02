// Windows runs a nested message loop while a window is being moved or sized.
// Dispatch a thread timer there. Never draw from an SDL event watch: SDL
// holds its watcher lock during the call, and converting a watched drop event
// also frees the string that the event pump still owns.
use sdl2::{EventPump, event::Event};
use std::time::Duration;

// The wait consumes the first event. Deliver it once, before any that
// arrived with it, inside the same Windows modal-loop guard as polling.
fn batch(events: &mut EventPump, wait: Option<Duration>) -> Vec<Event> {
    let Some(wait) = wait else {
        let first = events.wait_event();
        return std::iter::once(first).chain(events.poll_iter()).collect();
    };
    let ms = wait.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as u32;
    if ms == 0 {
        return events.poll_iter().collect();
    }
    let Some(first) = events.wait_event_timeout(ms) else {
        return vec![];
    };
    std::iter::once(first).chain(events.poll_iter()).collect()
}

#[cfg(not(windows))]
pub fn collect(
    events: &mut EventPump,
    wait: Option<Duration>,
    _step: &mut dyn FnMut(),
) -> Vec<Event> {
    batch(events, wait)
}

#[cfg(any(windows, test))]
mod held {
    use std::cell::Cell;

    thread_local! {
        static STEP: Cell<Option<*mut (dyn FnMut() + 'static)>> = const { Cell::new(None) };
    }

    #[allow(
        unsafe_code,
        reason = "lends the borrow to a Windows callback, whose arguments cannot carry it"
    )]
    pub fn during<T>(step: &mut dyn FnMut(), poll: impl FnOnce() -> T) -> T {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                STEP.set(None)
            }
        }
        // SAFETY: only the lifetime changes. Reset removes the pointer before
        // the borrow ends, including on unwind. Only run() can use it, on
        // this thread, and the caller cannot access step during the borrow.
        let ptr =
            unsafe { std::mem::transmute::<*mut dyn FnMut(), *mut (dyn FnMut() + 'static)>(step) };
        assert!(STEP.get().is_none());
        let _reset = Reset;
        STEP.set(Some(ptr));
        poll()
    }

    #[allow(
        unsafe_code,
        reason = "calls what `during` lent, which still holds the borrow"
    )]
    pub fn run() {
        if let Some(step) = STEP.take() {
            // SAFETY: during() still holds the borrow. Taking the pointer out
            // prevents re-entry even if rendering pumps more messages.
            unsafe { (*step)() }
            STEP.set(Some(step))
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code, reason = "SetTimer and KillTimer are C functions")]
mod timer {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetTimer(
            window: *mut c_void,
            id: usize,
            ms: u32,
            callback: unsafe extern "system" fn(*mut c_void, u32, usize, u32),
        ) -> usize;
        fn KillTimer(window: *mut c_void, id: usize) -> i32;
    }

    unsafe extern "system" fn tick(_: *mut c_void, _: u32, _: usize, _: u32) {
        super::held::run()
    }

    pub struct Timer(usize);
    impl Timer {
        pub fn start() -> Self {
            // SAFETY: a null window requests a generated ID and dispatches
            // tick on this thread. If unavailable, regular playback continues.
            Self(unsafe { SetTimer(null_mut(), 0, 16, tick) })
        }
    }
    impl Drop for Timer {
        fn drop(&mut self) {
            if self.0 != 0 {
                // SAFETY: same window and ID as above. A pending tick after
                // cancellation is harmless since no step is lent then.
                unsafe { KillTimer(null_mut(), self.0) };
            }
        }
    }
}
#[cfg(windows)]
pub use timer::Timer;

#[cfg(windows)]
pub fn collect(
    events: &mut EventPump,
    wait: Option<Duration>,
    step: &mut dyn FnMut(),
) -> Vec<Event> {
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
    use std::time::{Duration, Instant};
    let started = Instant::now();
    let mut panic = None;
    let list = held::during(
        &mut || {
            // Ordinary polls already have a redraw. Keep any panic on the Rust
            // side of the Windows callback and propagate it once polling ends.
            if wait.is_some_and(|d| started.elapsed() >= d + Duration::from_millis(16))
                && panic.is_none()
            {
                panic = catch_unwind(AssertUnwindSafe(&mut *step)).err();
            }
        },
        || batch(events, wait),
    );
    if let Some(payload) = panic {
        resume_unwind(payload);
    }
    list
}

#[test]
fn timer_only_steps_while_polling_and_never_recurses() {
    let mut n = 0;
    held::run();
    held::during(
        &mut || {
            n += 1;
            held::run()
        },
        || {
            held::run();
            held::run()
        },
    );
    held::run();
    assert_eq!(n, 2)
}

// Exercise SDL's actual queue. EventSender cannot construct a drop in SDL2.
#[cfg(test)]
#[allow(
    unsafe_code,
    reason = "sdl2 cannot make a drop event, so SDL's own queue gets one"
)]
fn send_drops(window: u32) {
    use sdl2::sys::{self, SDL_EventType::*};
    for (kind, text) in [
        (SDL_DROPFILE, c"film.mkv"),
        (SDL_DROPTEXT, c"captions"),
        (SDL_DROPFILE, c"été.webm"),
    ] {
        // SAFETY: SDL owns the duplicated C string on success and
        // rust-sdl2 frees it during polling. On failure we still own it.
        unsafe {
            let file = sys::SDL_strdup(text.as_ptr());
            assert!(!file.is_null());
            let mut event: sys::SDL_Event = std::mem::zeroed();
            event.drop = sys::SDL_DropEvent {
                type_: kind as u32,
                timestamp: 0,
                file,
                windowID: window,
            };
            if sys::SDL_PushEvent(&mut event) != 1 {
                sys::SDL_free(file.cast());
                panic!("SDL rejected the drop")
            }
        }
    }
}

#[cfg(test)]
pub fn exercise(ctx: &sdl2::Sdl, window: u32) {
    use sdl2::event::WindowEvent;
    let mut pump = ctx.event_pump().unwrap();
    let events = ctx.event().unwrap();
    #[cfg(windows)]
    let _timer = Timer::start();
    let _ = pump.poll_iter().count();
    let mut draws = 0;
    held::during(&mut || draws += 1, || {
        for win_event in [
            WindowEvent::FocusLost,
            WindowEvent::Exposed,
            WindowEvent::FocusGained,
        ] {
            events
                .push_event(Event::Window {
                    timestamp: 0,
                    window_id: window,
                    win_event,
                })
                .unwrap();
        }
        send_drops(window);
    });
    assert_eq!(draws, 0, "redraw from inside SDL event delivery");
    let batch = collect(&mut pump, Some(Duration::ZERO), &mut || {});
    verify_batch(batch);
}

#[cfg(test)]
fn verify_batch(batch: Vec<Event>) {
    use sdl2::event::WindowEvent;
    assert!(batch.iter().any(|e| matches!(
        e,
        Event::Window {
            win_event: WindowEvent::Exposed,
            ..
        }
    )));
    let drops: Vec<_> = batch
        .into_iter()
        .filter_map(|e| match e {
            Event::DropFile { filename, .. } => Some((true, filename)),
            Event::DropText { filename, .. } => Some((false, filename)),
            _ => None,
        })
        .collect();
    assert_eq!(
        drops,
        [
            (true, "film.mkv".into()),
            (false, "captions".into()),
            (true, "été.webm".into())
        ]
    );
}
