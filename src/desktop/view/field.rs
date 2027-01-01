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
        label(
            self.c,
            name,
            ((start, y), left - start),
            (self.f, TEXT, t.ink),
        );
        fill(self.c, area, t.panel);
        look::frame(self.c, area, t.accent);
        self.draw_edit(p, left + 4, width - 8, y);
        self.labels.mark(self.buttons.len(), name, false);
        self.buttons.push((r, Action::Field));
    }

    fn draw_edit(&mut self, p: &Player, first: i32, room: i32, y: i32) {
        let t = self.theme;
        let value = p.ui.field_value();
        let editor = &p.ui.editor;
        let caret = editor.position(value);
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
        label(self.c, shown, ((first, y), room), (self.f, TEXT, t.ink));
        fill(self.c, rect(pixel(caret), y - 12, 1, 16), t.ink);
    }

    fn visible_text<'a>(
        &self,
        s: &'a str,
        caret: usize,
        (x, room): (i32, i32),
        stops: &mut Vec<(i32, usize)>,
    ) -> &'a str {
        let width = |c| crate::ui_type::advance(&self.f.metrics(c, TEXT * zoom::get()));
        let room = zoom::at(room);
        let first = begin(&s[..caret], room, width);
        stops.clear();
        let mut at = 0;
        let mut last = first;
        stops.push((x, first));
        for (i, c) in s[first..].char_indices().take(300) {
            at += width(c);
            if at > room {
                break;
            }
            last = first + i + c.len_utf8();
            let offset = (at as f32 / zoom::get()).round() as i32;
            stops.push((x + offset, last));
        }
        &s[first..last]
    }
}

fn begin(s: &str, room: i32, width: impl Fn(char) -> i32) -> usize {
    let mut used = 0;
    let mut first = s.len();
    for (i, c) in s.char_indices().rev().take(300) {
        used += width(c);
        if used > room {
            break;
        }
        first = i;
    }
    first
}

#[test]
fn clips_at_a_character_boundary_in_pixel_space() {
    let text = "a界é";
    assert_eq!(&text[begin(text, 8, |_| 4)..], "界é");
    assert_eq!(begin(text, 0, |_| 4), text.len());
}
