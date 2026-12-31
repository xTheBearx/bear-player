//! Bear Design v1. Palette values are decoded once from the embedded pin.
//! Layout values used in const expressions are checked against the same pin.
use super::*;
use serde_json::Value;
use std::sync::LazyLock;

const SOURCE: &str = include_str!("../../../data/design/tokens.json");
static TOKENS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(SOURCE).expect("design tokens"));

pub(in crate::desktop) const MENU_ROW: i32 = 24;
pub(in crate::desktop) const SCROLL_BAR: i32 = 12;
pub(in crate::desktop) const MIN_HANDLE: i32 = 24;
pub(in crate::desktop) const DIALOG_MARGIN: i32 = 11;
pub(in crate::desktop) const DIALOG_TITLE: i32 = 32;
pub(in crate::desktop) const INDICATOR: i32 = 14;
pub(in crate::desktop) const INDICATOR_GAP: i32 = 6;
pub(in crate::desktop) const TOOLTIP_MAX: i32 = 400;
pub(in crate::desktop) const DELAY: Duration = Duration::from_millis(500);
pub(in crate::desktop) const SLIDE: Duration = Duration::from_millis(150);
pub(in crate::desktop) const SIDE: i32 = 300;
pub(in crate::desktop) const SPLITTER: i32 = 4;
pub(in crate::desktop) const STATUS: i32 = 32;
pub(in crate::desktop) const TAB_ROW: i32 = 28;
pub(in crate::desktop) const OUTCOME: Duration = Duration::from_secs(2);
pub(in crate::desktop) const SPINNER: Duration = Duration::from_millis(110);
pub(in crate::desktop) const BODY: f32 = 12.;
pub(in crate::desktop) const FOCUS: i32 = 2;
pub(in crate::desktop) const CONTROL_RADIUS: i32 = 2;
pub(in crate::desktop) const ICON_LINE: f32 = 1.3;
pub(in crate::desktop) const GLASS_RADIUS: i32 = 6;
pub(in crate::desktop) const SCRIM: Color = Color::RGBA(0, 0, 0, 161);
pub(super) const GLASS: Color = Color::RGBA(20, 22, 26, 219);

pub(super) static LIGHT: LazyLock<Theme> = LazyLock::new(|| palette("light"));
pub(super) static DARK: LazyLock<Theme> = LazyLock::new(|| palette("dark"));

fn named(group: &Value, key: &str) -> Color {
    let hex = group[key].as_str().expect("design color");
    rgb(u32::from_str_radix(&hex[1..], 16).expect("RGB"))
}

fn palette(kind: &str) -> Theme {
    from_colors(|key| named(&TOKENS["colors"][kind], key))
}

fn from_colors(c: impl Fn(&str) -> Color) -> Theme {
    Theme {
        window: c("window"),
        panel: c("panel"),
        chrome: c("chrome"),
        button: c("button"),
        button_hover: c("button-hover"),
        down: c("button-down"),
        hover: c("hover"),
        ink: c("text"),
        muted: c("muted"),
        faint: c("disabled"),
        accent: c("accent"),
        selection: c("selection"),
        on_selection: c("on-selection"),
        chip: c("toggle-bg"),
        on_chip: c("on-toggle"),
        edge: c("border"),
        outline: c("button-border"),
        name: c("name"),
        warn: c("warn"),
        on_state: c("on-state"),
        pass: c("pass"),
        fail: c("fail"),
        level: c("idle"),
        lock: c("chosen"),
        lock_fill: c("chosen-bg"),
        on_lock: c("on-chosen"),
    }
}

pub(super) static OVERLAY: LazyLock<Theme> = LazyLock::new(|| {
    let c = |key| named(&TOKENS["overlay"], key);
    Theme {
        ink: c("text"),
        muted: c("muted"),
        edge: c("border"),
        outline: c("track"),
        hover: c("hover"),
        chip: c("chosen-key-bg"),
        on_chip: c("on-chosen-key"),
        ..*DARK
    }
});

#[test]
fn check_pin_and_type_roles() {
    use sha2::{Digest, Sha256};
    let source = SOURCE.replace("\r\n", "\n");
    let digest = format!("{:x}", Sha256::digest(source));
    let pin = concat!(
        "42d6da7fa78e8b52133a59dfc5bcbdc1",
        "858483fb1c539abbb5b512a5c14c27d5"
    );
    assert_eq!(digest, pin, "Check updates against Bear Design first");
    assert_eq!(TOKENS["version"], 1);
    assert_eq!(TOKENS["fonts"]["ui"][0], "Inter");
    assert_eq!(TOKENS["fonts"]["mono"][0], "JetBrains Mono NL");
    assert_eq!(TOKENS["text"]["body"], BODY as i32);
    assert_eq!(
        TOKENS["sizes"]["icon-line"].as_f64().unwrap() as f32,
        ICON_LINE
    );
}

#[test]
fn motion_matches_palette_revision() {
    assert_eq!(TOKENS["motion"]["outcome-ms"], OUTCOME.as_millis() as u64);
    assert_eq!(
        TOKENS["motion"]["spinner-frame-ms"],
        SPINNER.as_millis() as u64
    );
    assert_eq!(TOKENS["motion"]["slide-ms"], SLIDE.as_millis() as u64);
    assert_eq!(
        TOKENS["motion"]["tooltip-delay-ms"],
        DELAY.as_millis() as u64
    );
}

#[test]
fn layout_matches_palette_revision() {
    let sizes = &TOKENS["sizes"];
    for (key, n) in [
        ("menu-row", MENU_ROW),
        ("side-panel-media", SIDE),
        ("splitter", SPLITTER),
        ("status-bar", STATUS),
        ("tab-row", TAB_ROW),
        ("tooltip-max", TOOLTIP_MAX),
        ("dialog-margin", DIALOG_MARGIN),
        ("dialog-title", DIALOG_TITLE),
        ("indicator", INDICATOR),
        ("indicator-gap", INDICATOR_GAP),
        ("scroll-bar", SCROLL_BAR),
        ("scroll-handle-min", MIN_HANDLE),
        ("focus-line", FOCUS),
        ("radius-control", CONTROL_RADIUS),
        ("radius-glass", GLASS_RADIUS),
    ] {
        assert_eq!(sizes[key], n, "{key}");
    }
    for (key, color) in [("glass", GLASS), ("scrim", SCRIM)] {
        let (r, g, b, a) = color.rgba();
        let alpha = f64::from(a) / 255.;
        let text = format!("rgba({r}, {g}, {b}, {alpha:.2})");
        assert_eq!(TOKENS["overlay"][key], text);
    }
}

#[cfg(test)]
fn ratio(a: Color, b: Color) -> f64 {
    fn channel(v: u8) -> f64 {
        let v = f64::from(v) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }
    let luma = |c: Color| {
        let (r, g, b, _) = c.rgba();
        0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
    };
    let (x, y) = (luma(a), luma(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[test]
fn selected_words_and_ticks_are_legible_for_all_accents() {
    for look in Look::ALL {
        for custom in (0..COLORS.len()).map(Some).chain([None]) {
            let theme = look.theme(custom);
            let row = theme.selected();
            for text in [row.name, row.ink, row.muted] {
                assert!(ratio(text, row.selection) >= 4.5);
            }
            assert!(ratio(row.accent, row.selection) >= 3.);
            assert!(ratio(theme.ink, theme.hover) >= 4.5);
        }
    }
}

#[test]
fn system_changes_only_affect_follow_system() {
    for light in [true, false, true] {
        let actual = Look::System.palette(None, light);
        let fixed = if light { *LIGHT } else { *DARK };
        assert_eq!(actual.panel, fixed.panel);
        assert_eq!(Look::Light.palette(None, light).ink, LIGHT.ink);
        assert_eq!(Look::Dark.palette(None, light).ink, DARK.ink);
        assert_eq!(Look::Contrast.palette(None, light).ink, Color::WHITE);
    }
}
