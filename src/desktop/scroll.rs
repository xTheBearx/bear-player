//! Move queue, details and popup scroll thumbs using the painted geometry.

use super::*;

pub(super) struct Drag {
    start: i32,
    distance: i32,
    maximum: usize,
    panel: Panel,
}

enum Panel {
    Queue,
    Details,
    Menu,
    Child,
    CaptionList(usize),
}

type Page = (usize, usize, usize);

impl Desktop {
    fn panel(&self, point: (i32, i32), shown: usize) -> Panel {
        if self.menu == Some(Menu::Style) {
            return Panel::CaptionList(shown);
        }
        if self.menu.is_some() {
            let child = self.beside.areas.and_then(|v| v.1);
            if child.is_some_and(|r| r.contains_point(point)) {
                Panel::Child
            } else {
                Panel::Menu
            }
        } else if self.over.unwrap_or(self.facts && !self.full) {
            Panel::Details
        } else {
            Panel::Queue
        }
    }

    pub(super) fn grab_scroll(&mut self, point: (i32, i32), data: Page) {
        let tracks = self.buttons.iter().rev();
        let Some(&(r, _)) = tracks
            .filter(|v| matches!(v.1, Action::Scroll(..)))
            .find(|v| v.0.contains_point(point))
        else {
            return;
        };
        let (first, shown, all) = data;
        let Some(thumb) = view::thumb_rect(r, first, shown, all) else {
            return;
        };
        let offset = if thumb.contains_point(point) {
            point.1 - thumb.y()
        } else {
            thumb.height() as i32 / 2
        };
        self.scrolling = Some(Drag {
            start: r.y() + offset,
            distance: (r.height() - thumb.height()) as i32,
            maximum: all - shown,
            panel: self.panel(point, shown),
        });
        self.beside.nav.pointer();
        self.drag_to(point.1);
    }

    pub(super) fn drag_to(&mut self, y: i32) -> bool {
        let Some(scroll) = &self.scrolling else {
            return false;
        };
        let value = scroll.value(y);
        match scroll.panel {
            Panel::Queue => self.offset = value,
            Panel::Details => self.scroll = value,
            Panel::Menu => self.page = value,
            Panel::Child => self.beside.nav.first = value,
            Panel::CaptionList(shown) => self.sub.scroll_list(value, shown),
        }
        true
    }
}

impl Drag {
    fn value(&self, y: i32) -> usize {
        let pixels = y.saturating_sub(self.start).clamp(0, self.distance);
        let fraction = f64::from(pixels) / f64::from(self.distance.max(1));
        (fraction * self.maximum as f64).round() as usize
    }
}

#[test]
fn dragging_stops_at_the_last_page_and_releases_cleanly() {
    let mut ui = Desktop::default();
    let r = Rect::new(14, 10, 6, 224);
    let scroll = Action::Scroll(0, 10, 10000);
    ui.buttons.push((r, scroll));
    ui.grab_scroll((15, 12), (0, 10, 10000));
    assert!(ui.drag_to(112));
    assert_eq!(ui.offset, 4995);
    assert!(ui.drag_to(500));
    assert_eq!(ui.offset, 9990);
    ui.scrolling = None;
    assert!(!ui.drag_to(0));
    assert_eq!(ui.offset, 9990);
}
