//! Regain focus after menu clicks and regular display and audio changes.

use super::*;
use library::Decision;

// SDL can deliver these events but cannot enqueue them through push_event.
// Inject them into the collected batch before the normal event dispatcher.
static DEVICES: AtomicBool = AtomicBool::new(false);

/// Locate the button only when replacing the synthetic queue. Never
/// authorize another operation that happens to share the same dialog.
pub(super) fn replace_row(p: &Player) -> Option<Rect> {
    if p.ui.menu != Some(Menu::Unsaved) || !p.ui.lib.replacing_queue() {
        return None;
    }
    p.ui.buttons.iter().find_map(|(r, action)| match action {
        Action::Resolve(Decision::Discard) => Some(*r),
        _ => None,
    })
}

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
    pub(super) fn restore_film(&mut self, film: &str) {
        let scan = self.initial_scan;
        let ready = |b: &Beat| b.ready && b.scanning == scan;
        if ready(&self.look()) {
            return;
        }
        *DROP.lock().unwrap() = Some((film.into(), scan));
        self.until("The film does not open", |b| {
            ready(b) || b.replace_row.is_some()
        });
        if let Some(row) = self.look().replace_row {
            let at = row.center();
            self.go(at.x, at.y, false);
            self.button(true);
            self.button(false);
            self.until("The confirmed film does not open", ready);
        }
    }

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
