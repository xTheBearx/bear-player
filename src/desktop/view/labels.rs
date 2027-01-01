//! Menu row data and text layout shared by menu builders and views.
use crate::desktop::{Action, Menu};
use bear_player::font::Font;

pub(super) type Row = (String, Action, bool);

/// Menus over the picture and their titles.
pub(in crate::desktop) const TITLES: [(Menu, &str); 8] = [
    (Menu::Files, "File"),
    (Menu::View, "View"),
    (Menu::Play, "Playback"),
    (Menu::Audio, "Audio"),
    (Menu::Subtitles, "Captions"),
    (Menu::Video, "Video"),
    (Menu::Recent, "Recent"),
    (Menu::Help, "Help"),
];
/// Shown at the right end of the status bar.
pub(in crate::desktop) const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));

/// Break a text into lines of a limited width, between words if possible.
pub(super) fn wrap(f: &Font, s: &str, px: f32, width: i32) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut used = 0;
    for word in s.split_inclusive(' ').take(2000) {
        let n = crate::ui_type::width(f, word.chars(), px);
        if used > 0 && used + n > width {
            lines.push(String::new());
            used = 0
        }
        for ch in word.chars() {
            let n = crate::ui_type::width(f, std::iter::once(ch), px);
            if used + n > width {
                lines.push(String::new());
                used = 0
            }
            lines.last_mut().unwrap().push(ch);
            used += n
        }
    }
    lines
}
