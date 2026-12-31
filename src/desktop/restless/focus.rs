//! Regain focus after menu clicks and regular display and audio changes.

use super::*;

// SDL can deliver these events but cannot enqueue them through push_event.
// Inject them into the collected batch before the normal event dispatcher.
static DEVICES: AtomicBool = AtomicBool::new(false);

pub(in crate::desktop) fn inject(mut list: Vec<Event>) -> Vec<Event> {
    if DEVICES.swap(false, Ordering::AcqRel) {
        list.extend([
            Event::RenderDeviceReset { timestamp: 0 },
            Event::AppDidEnterForeground { timestamp: 0 },
            Event::AudioDeviceRemoved {
                timestamp: 0,
                which: 0,
                iscapture: false,
            },
            Event::AudioDeviceAdded {
                timestamp: 0,
                which: 0,
                iscapture: false,
            },
        ]);
    }
    list
}

impl Hand {
    fn refresh_devices(&mut self) {
        self.window(WindowEvent::DisplayChanged(0));
        DEVICES.store(true, Ordering::Release);
    }

    pub(super) fn exercise_focus(&mut self, film: &str) {
        while BEAT.lock().unwrap().is_none() {
            std::thread::sleep(Duration::from_millis(10))
        }
        self.until("The film does not open", |b| b.ready);
        self.rest(300);
        self.known(film);
        self.focus_cycles(number("BEAR_FOCUS", 0));
    }
    fn focus_cycles(&mut self, count: u64) {
        for i in 0..count {
            if self.fault.is_some() {
                break;
            }
            let titles = self.look().titles;
            if titles.is_empty() {
                self.fault = Some("No menu titles after focus loss".into());
                break;
            }
            let at = titles[i as usize % titles.len()].0.center();
            self.go(at.x, at.y, false);
            self.button(true);
            self.window(WindowEvent::FocusLost);
            self.window(WindowEvent::FocusGained);
            self.button(false);
            if i % 50 == 0 {
                self.refresh_devices();
            }
            self.settle();
        }
        if count > 0 {
            self.window(WindowEvent::FocusLost);
            self.window(WindowEvent::FocusGained);
            self.settle();
        }
    }
}
