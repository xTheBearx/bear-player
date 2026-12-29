// Windows keeps the program in a loop of its own while someone holds the title
// bar, an edge of the window or its menu. SDL then reports every few
// milliseconds that the window has to be drawn, so the film can go on.
use sdl2::{EventPump, event::Event};

#[cfg(not(windows))]
pub fn collect(events: &mut EventPump, _step: &mut dyn FnMut()) -> Vec<Event> {
    events.poll_iter().collect()
}
#[cfg(windows)]
mod held {
    use std::cell::Cell;
    thread_local! {
        /// What to do meanwhile, only set while events are collected.
        static STEP: Cell<Option<*mut (dyn FnMut() + 'static)>> = const { Cell::new(None) };
    }
    pub struct Lent;
    impl Lent {
        #[allow(unsafe_code)]
        pub fn new(step: &mut dyn FnMut()) -> Self {
            // SAFETY: only the lifetime changes. `Lent` takes the pointer back
            // before the borrow ends, as `collect` keeps both.
            let step: *mut (dyn FnMut() + 'static) =
                unsafe { std::mem::transmute(step as *mut dyn FnMut()) };
            STEP.set(Some(step));
            Self
        }
    }
    impl Drop for Lent {
        fn drop(&mut self) {
            STEP.set(None)
        }
    }
    #[allow(unsafe_code)]
    pub fn run() {
        // Taken out meanwhile, so that it cannot run within itself.
        if let Some(step) = STEP.take() {
            // SAFETY: `Lent` still exists, or there would be no pointer, and
            // the borrower only waits for events.
            unsafe { (*step)() }
            STEP.set(Some(step))
        }
    }
}
#[cfg(windows)]
pub fn collect(events: &mut EventPump, step: &mut dyn FnMut()) -> Vec<Event> {
    let _lent = held::Lent::new(step);
    events.poll_iter().collect()
}
/// Call the step whenever Windows holds the program up.
#[cfg(windows)]
pub fn watch(events: &sdl2::EventSubsystem) -> impl Sized + use<> {
    use sdl2::event::WindowEvent;
    events.add_event_watch(|e| {
        if let Event::Window {
            win_event: WindowEvent::Exposed,
            ..
        } = e
        {
            held::run()
        }
    })
}
#[cfg(all(test, windows))]
#[test]
fn steps_only_while_lent() {
    let mut n = 0;
    held::run();
    let mut step = || n += 1;
    {
        let _lent = held::Lent::new(&mut step);
        held::run();
        held::run()
    }
    held::run();
    assert_eq!(n, 2)
}
