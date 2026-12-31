//! Lay out a clipped single-line field and its exact pointer boundaries.

use super::*;

impl Bar<'_> {
    pub(super) fn field(&mut self, r: Rect, name: &str, p: &Player) {
        let t = self.theme;
        let start = r.x() + 12;
        let left = start + measure(self.f, name, TEXT) + 10;
        let width = r.right() - left - 12;
        let y = r.center().y + 4;
        let area = rect(left, r.y() + 1, width, r.height() as i32 - 2);
        label(self.c, self.f, name, (start, y), TEXT, t.ink, left - start);
        fill(self.c, area, t.panel);
        look::frame(self.c, area, t.accent);
        let value = p.ui.field_value();
        let editor = &p.ui.editor;
        let caret = editor.position(value);
        let first = left + 4;
        let room = width - 8;
        let mut stops = editor.positions.borrow_mut();
        let shown = self.visible_text(value, caret, (first, room), &mut stops);
        let chosen = editor.selection(value);
        let pixel = |n| {
            stops
                .iter()
                .find(|v| v.1 >= n)
                .map_or(first + room, |v| v.0)
        };
        let begin = pixel(chosen.start);
        let end = pixel(chosen.end);
        if end > begin {
            fill(self.c, rect(begin, y - 12, end - begin, 16), t.selection);
        }
        label(self.c, self.f, shown, (first, y), TEXT, t.ink, room);
        fill(self.c, rect(pixel(caret), y - 12, 1, 16), t.ink);
        self.labels.mark(self.buttons.len(), name, false);
        self.buttons.push((r, Action::Field));
    }

    fn visible_text<'a>(
        &self,
        s: &'a str,
        caret: usize,
        (x, room): (i32, i32),
        stops: &mut Vec<(i32, usize)>,
    ) -> &'a str {
        let width = |c| zoom::width(self.f, std::iter::once(c), TEXT);
        let mut used = 0;
        let mut first = caret;
        for (i, c) in s[..caret].char_indices().rev().take(300) {
            used += width(c);
            if used > room {
                break;
            }
            first = i;
        }
        stops.clear();
        let mut at = x;
        let mut last = first;
        stops.push((x, first));
        for (i, c) in s[first..].char_indices().take(300) {
            at += width(c);
            if at > x + room {
                break;
            }
            last = first + i + c.len_utf8();
            stops.push((at, last));
        }
        &s[first..last]
    }
}
