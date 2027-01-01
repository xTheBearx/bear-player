//! Seeded mouse, menu, keyboard and focus-switching exercises.
use super::*;

impl Hand {
    pub(super) fn step(&mut self) {
        match self.below(100) {
            // The menus, and what is in them.
            0..15 => {
                let x = self.below(430);
                self.go(x, 14, false);
                self.button(true);
                self.button(false)
            }
            15..55 => self.recent_button(),
            55..60 => {
                let (x, y) = (self.below(1100), self.below(680));
                self.go(x, y, false)
            }
            60..86 => self.press_and_drag(),
            86..88 => self.switch_during_drag(),
            88..90 => self.wheel(),
            90..95 => {
                let all = [K::V, K::T, K::A, K::J, K::F4, K::D, K::F, K::Right, K::Down];
                let k = all[self.below(all.len() as i32) as usize];
                self.key(k)
            }
            _ => self.leave_and_return(),
        }
        let ms = [0, 5, 20, 40][self.below(4) as usize];
        self.rest(ms)
    }

    fn leave_and_return(&mut self) {
        self.window(WindowEvent::Leave);
        self.window(WindowEvent::FocusLost);
        self.rest(60);
        self.window(WindowEvent::FocusGained);
        self.window(WindowEvent::Exposed)
    }

    fn recent_button(&mut self) {
        // Mostly what was drawn last, such as the rows of a menu.
        let all = self.look().places;
        let n = all.len() as i32;
        let i = (n - 1 - self.below(16)).max(0);
        if let Some(r) = all.get(i as usize) {
            let (w, h) = (r.width() as i32, r.height() as i32);
            let (x, y) = (r.x() + self.below(w), r.y() + self.below(h));
            self.go(x, y, false);
            if self.below(2) == 0 {
                self.button(true);
                self.button(false)
            }
        }
    }

    fn press_and_drag(&mut self) {
        self.button(true);
        if self.below(3) == 0 {
            let (x, y) = (self.below(1100), self.below(680));
            self.go(x, y, true)
        }
        // Another program may get to know that it was let go.
        if self.below(6) > 0 {
            self.button(false)
        }
    }

    /// Hold the seek bar or a file in the queue and switch windows.
    fn switch_during_drag(&mut self) {
        let (left, width, top) = self.look().track;
        let (x, y) = if self.below(4) == 0 {
            (900, 110 + self.below(60))
        } else {
            (left + self.below(width.max(1)), top + 6)
        };
        self.settle();
        if self.look().menu.is_some() {
            // Without a menu that ends the player.
            self.key(K::Escape);
            self.settle()
        }
        self.go(x, y, false);
        self.settle();
        self.button(true);
        self.go(x + 9, y, true);
        self.window(WindowEvent::FocusLost);
        self.rest(60);
        self.window(WindowEvent::FocusGained)
    }

    fn wheel(&mut self) {
        let y = self.below(3) - 1;
        self.push(Event::MouseWheel {
            timestamp: 0,
            window_id: self.window,
            which: 0,
            x: 0,
            y,
            direction: MouseWheelDirection::Normal,
            precise_x: 0.,
            precise_y: y as f32,
            mouse_x: self.mouse.0,
            mouse_y: self.mouse.1,
        })
    }
}
