//! Terminal status has a sign as well as a color and never decides retry.
use super::*;
use look::tokens::{OUTCOME, SPINNER};
use std::sync::LazyLock;

#[derive(Default)]
pub(in crate::desktop) struct Feedback {
    last: Option<(Instant, bool, String)>,
}

impl Feedback {
    fn update(&mut self, message: &mut String, now: Instant) {
        let Some((start, success, text)) = &self.last else {
            return;
        };
        if message != text {
            self.last = None;
        } else if now.saturating_duration_since(*start) >= OUTCOME {
            if *success {
                message.clear();
            }
            self.last = None;
        }
    }

    pub(in crate::desktop) fn expired(&self) -> bool {
        self.deadline() == Some(Duration::ZERO)
    }

    pub(in crate::desktop) fn deadline(&self) -> Option<Duration> {
        self.last
            .as_ref()
            .map(|(start, ..)| OUTCOME.saturating_sub(start.elapsed()))
    }

    pub(in crate::desktop) fn result(&self) -> Option<bool> {
        self.last.as_ref().map(|(_, ok, _)| *ok)
    }
}

impl Player {
    pub(in crate::desktop) fn note_result(&mut self, ok: bool, text: String) {
        let sign = if ok { "✓" } else { "✕" };
        self.msg = format!("{sign} {text}");
        self.ui.feedback.last = Some((Instant::now(), ok, self.msg.clone()));
    }
}

pub(in crate::desktop) fn tick(p: &mut Player) {
    p.ui.feedback.update(&mut p.msg, Instant::now());
}

fn spinner() -> char {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    let frame = START.elapsed().as_millis() / SPINNER.as_millis();
    ['◐', '◓', '◑', '◒'][frame as usize % 4]
}

fn ongoing(p: &Player) -> Option<(&'static str, Menu)> {
    let ui = &p.ui;
    if ui.mend.busy() {
        return Some((
            "Repairing · progress and cancel…",
            Menu::Hevc(mend::Prompt::Activity(0)),
        ));
    }
    if ui.analysis.busy() {
        return Some(("Analyzing timeline · cancel in Playback", Menu::Play));
    }
    if ui.defaults.busy() {
        return Some(("Updating default apps…", Menu::Defaults));
    }
    if ui.updates.busy() {
        return Some(("Updating · progress and cancel…", Menu::Updates));
    }
    None
}

pub(super) fn draw(b: &mut Bar, p: &Player, area: Rect, status: &str) {
    let theme = b.theme;
    let mut text = status.to_string();
    let mut ink = theme.muted;
    let mut destination = None;
    if let Some((task, menu)) = ongoing(p) {
        text = format!("{} {task}", spinner());
        destination = Some(menu);
    } else if let Some(ok) = p.ui.feedback.result() {
        let fill = if ok { theme.pass } else { theme.fail };
        badge(b, area, &text, fill);
        ink = theme.on_state;
        if !ok {
            destination = Some(Menu::Diagnostics);
        }
    } else if notable(p) {
        if !text.starts_with('✕') {
            text.insert_str(0, "⚠ ");
        }
        badge(b, area, &text, theme.warn);
        ink = theme.on_state;
        destination = Some(Menu::Diagnostics);
    }
    let at = (area.x() + 6, area.center().y + 4);
    label(b.c, &text, (at, area.width() as i32 - 12), (b.f, TEXT, ink));
    if let Some(menu) = destination {
        b.buttons.push((area, Action::Menu(menu)));
    }
}

fn badge(b: &mut Bar, area: Rect, text: &str, color: Color) {
    let width = (measure(b.f, text, TEXT) + 12).min(area.width() as i32);
    let badge = rect(area.x(), area.y(), width, area.height() as i32);
    fill(b.c, badge, color);
}

#[test]
fn results_expire_in_two_seconds_without_losing_causes_or_later_messages() {
    let t = Instant::now();
    for ok in [true, false] {
        let mut text = "result".to_string();
        let mut state = Feedback {
            last: Some((t, ok, text.clone())),
        };
        state.update(&mut text, t + Duration::from_millis(1999));
        assert_eq!(state.result(), Some(ok));
        state.update(&mut text, t + Duration::from_secs(2));
        assert_eq!(state.result(), None);
        assert_eq!(text.is_empty(), ok);
    }
    let mut state = Feedback {
        last: Some((t, true, "old".into())),
    };
    let mut text = "new".to_owned();
    state.update(&mut text, t + OUTCOME);
    assert_eq!(text, "new");
}
