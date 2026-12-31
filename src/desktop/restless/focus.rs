//! Regain focus after menu clicks and regular display and audio changes.

use super::*;
use library::Decision;

// SDL can deliver these events but cannot enqueue them through push_event.
// Inject them into the collected batch before the normal event dispatcher.
static DEVICES: AtomicBool = AtomicBool::new(false);

pub(super) fn quit_row(buttons: &[(Rect, Action)]) -> Option<Rect> {
    buttons.iter().find_map(|(r, a)| match a {
        Action::Quit => Some(*r),
        _ => None,
    })
}

#[test]
fn reserve_only_the_quit_button_for_shutdown() {
    let scan = Rect::new(0, 100, 200, 24);
    let exit = Rect::new(0, 124, 200, 24);
    let rows = [(scan, Action::Scan), (exit, Action::Quit)];
    assert_eq!(quit_row(&rows), Some(exit));
    assert_eq!(quit_row(&rows[..1]), None);
}

/// Never authorize another operation that shares the same dialog.
pub(super) fn discard_row(p: &Player, expected: bool) -> Option<Rect> {
    if !expected || p.ui.menu != Some(Menu::Unsaved) {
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
    fn click_row(&mut self, row: Rect) {
        let at = row.center();
        self.go(at.x, at.y, false);
        self.button(true);
        self.button(false);
    }

    /// Close through the normal event loop even after random queue edits.
    pub(super) fn finish(&mut self) {
        assert!(!OVER.load(Ordering::Acquire), "Premature player exit");
        self.push(Event::Quit { timestamp: 0 });
        let start = Instant::now();
        let mut answered = false;
        while !OVER.load(Ordering::Acquire) {
            let state = self.look();
            if !answered && let Some(row) = state.confirm_quit {
                self.click_row(row);
                answered = true;
            }
            if start.elapsed() > Duration::from_secs(8) {
                panic!("Quit did not finish, {}", state.about);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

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
            self.click_row(row);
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
