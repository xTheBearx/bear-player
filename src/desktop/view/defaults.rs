//! File associations are staged until the user submits a nonempty selection.
use super::*;
use associations::{GROUPS, Picker, TYPES};
use dials::Pill;

const WIDTH: i32 = 746;
const HEIGHT: i32 = 434;
const MARGIN: i32 = look::tokens::DIALOG_MARGIN + 2;

fn submit(count: usize, busy: bool) -> Action {
    if count == 0 || busy {
        Action::Keep
    } else {
        Action::ApplyDefaults
    }
}

impl Bar<'_> {
    pub(super) fn defaults(&mut self, w: i32, h: i32, ui: &Desktop) {
        let picker = &ui.defaults;
        let area = rect((w - WIDTH) / 2, (h - HEIGHT) / 2, WIDTH, HEIGHT);
        self.dialog(area, "Open with Bear Player", Action::Hide);
        let (x, y) = (area.x() + MARGIN, area.y() + 62);
        let hint = if cfg!(windows) {
            "Select extensions, then confirm each default in Windows Settings."
        } else {
            "Select file types. Types that share a MIME type change together."
        };
        let width = WIDTH - MARGIN * 2;
        label(
            self.c,
            hint,
            ((x, y), width),
            (self.f, TEXT, self.theme.ink),
        );
        self.types((x, y + 12), picker, &ui.pills[3]);
        let at = (x, area.bottom() - 59);
        let note = "Other default applications stay unchanged.";
        label(self.c, note, (at, width), (self.f, TEXT, self.theme.muted));
        self.apply_types(area, picker);
    }

    fn types(&mut self, (x, y): (i32, i32), picker: &Picker, pill: &Pill) {
        let choices: Vec<_> = GROUPS
            .iter()
            .enumerate()
            .map(|(i, name)| (None, *name, Action::Group(i)))
            .collect();
        self.switch((x, y, 26), &choices, Some(110), pill);
        let group = TYPES
            .iter()
            .enumerate()
            .filter(|(_, t)| t.group == picker.group);
        let cols = group.clone().count().div_ceil(8).max(4);
        let width = (WIDTH - 2 * MARGIN) / cols as i32;
        for (n, (i, item)) in group.enumerate() {
            let left = x + (n % cols) as i32 * width;
            let top = y + 38 + (n / cols) as i32 * 29;
            let action = if picker.busy() {
                Action::Keep
            } else {
                Action::FileType(i)
            };
            let selected = picker.selected.contains(&i);
            self.tick_row(
                rect(left, top, width, 24),
                (item.extensions, action, selected),
            );
        }
    }

    fn apply_types(&mut self, area: Rect, picker: &Picker) {
        let n = picker.selected.len();
        let y = area.bottom() - MARGIN - 28;
        let clear = if picker.busy() || n == 0 {
            Action::Keep
        } else {
            Action::ResetSelection
        };
        let left = rect(area.x() + MARGIN, y, 124, 28);
        self.button(left, "Clear selection", clear, false);
        let x = area.right() - MARGIN - 86;
        let verb = if picker.busy() {
            "◐ Updating defaults…"
        } else if cfg!(windows) {
            "Open Windows Settings"
        } else {
            "Apply selected"
        };
        let at = rect(x - 218, y, 212, 28);
        self.primary(at, &format!("{verb} ({n})"), submit(n, picker.busy()));
        self.button(rect(x, y, 86, 28), "Cancel", Action::Hide, false);
    }
}

#[test]
fn default_associations_cannot_be_applied_or_reset_by_a_disabled_button() {
    for (count, busy) in [(0, false), (0, true), (1, true), (500, true)] {
        assert!(matches!(submit(count, busy), Action::Keep));
    }
    assert!(matches!(submit(1, false), Action::ApplyDefaults));
}
