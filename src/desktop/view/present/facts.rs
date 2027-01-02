//! Give mutable status facts destinations and keep version last.
use super::*;

fn summary(p: &Player) -> Vec<(String, Option<Menu>)> {
    let mut parts = vec![];
    if let Some(d) = p.loader.details() {
        let short = |s: &String| s.split(" (").next().unwrap_or(s).to_string();
        parts.extend(d.summary.iter().map(|s| (short(s), None)))
    }
    if !p.is_still() && p.media.as_ref().is_some_and(|m| m.audio_tracks() > 1) {
        let track = format!("Track {}", p.ui.audio_index + 1);
        parts.push((track, Some(Menu::Audio)))
    }
    if !p.is_still() && p.delay.abs() > 0.01 {
        let delay = format!("Captions {:+.1} s", p.delay);
        parts.push((delay, Some(Menu::Subtitles)))
    }
    if !p.is_still() && p.speed != 1. {
        parts.push((format!("{:.2}×", p.speed), Some(Menu::Play)))
    }
    if p.diagnostics {
        parts.clear()
    }
    parts.push((VERSION.into(), None));
    parts
}

pub(super) fn footer(b: &mut Bar, p: &Player, w: i32, bottom: i32) {
    let (f, theme) = (b.f, b.theme);
    let status = still::instructions(p);
    let mut end = w - 8;
    for (part, destination) in summary(p).iter().rev() {
        let n = measure(f, part, TEXT);
        if end - n < w / 2 {
            break;
        }
        let at = (end - n - 8, bottom + 100);
        let mut ink = theme.muted;
        if let Some(menu) = destination {
            let slot = rect(at.0 - 7, bottom + 81, n + 14, 30);
            if slot.contains_point(b.mouse) {
                fill(b.c, slot, theme.hover);
                ink = theme.ink;
            }
            b.buttons.push((slot, Action::Menu(*menu)));
        }
        b.text.label(b.c, part, (at, n + 4), (f, TEXT, ink));
        end -= n + 17;
        look::line(b.c, (end, bottom + 88), (end, bottom + 104), theme.edge)
    }
    let area = rect(8, bottom + 84, end - 16, 24);
    feedback::draw(b, p, area, &status);
}
