//! Measure switch options and animate the selection inside their hit areas.
use super::*;
type OptionLabel<'a> = (Option<Icon>, &'a str, Action);

fn layout((x, y, height): (i32, i32, i32), widths: impl Iterator<Item = i32>) -> (Vec<Rect>, i32) {
    let mut left = x + 1;
    let spots = widths.map(|width| {
        let r = rect(left, y + 1, width, height - 2);
        left = r.right();
        r
    });
    let spots = spots.collect::<Vec<_>>();
    (spots, left + 1 - x)
}
fn indicator(spots: &[Rect], at: f32, y: i32, height: i32) -> Rect {
    let at = at.clamp(0., spots.len() as f32 - 1.);
    let (a, b) = (spots[at.floor() as usize], spots[at.ceil() as usize]);
    let between = |a: i32, b: i32| a + ((b - a) as f32 * at.fract()).round() as i32;
    let (l, r) = (between(a.x(), b.x()), between(a.right(), b.right()));
    rect(l + 1, y + 2, r - l - 2, height - 4)
}

const ICON_BOX: i32 = 16;
const ICON_GAP: i32 = 3;
const PADDING: i32 = 12;

struct Contents {
    icon: Option<(i32, i32)>,
    baseline: (i32, i32),
}

fn content_width(text: i32, icon: bool) -> i32 {
    text + if icon { ICON_BOX + ICON_GAP } else { 0 }
}

// The label painter elides names at this width. Keep the whole name in
// the accessibility tree and in the tooltip for long embedded font names.
fn text_room(r: Rect, width: i32, icon: bool) -> i32 {
    let margin = content_width(0, icon) + 12;
    width.min((r.width() as i32 - margin).max(0))
}

// Center the icon and its label as a single group, even for fixed-width cells.
// With an icon, align the body text with Queue and Details on the same row.
fn contents(r: Rect, text: i32, has_icon: bool) -> Contents {
    let left = r.x() + (r.width() as i32 - content_width(text, has_icon)) / 2;
    let y = r.center().y;
    let icon = has_icon.then_some((left + ICON_BOX / 2, y));
    let baseline = if has_icon {
        (left + ICON_BOX + ICON_GAP, y + 5)
    } else {
        (r.center().x - text / 2, y + 4)
    };
    Contents { icon, baseline }
}

impl Bar<'_> {
    fn switch_track(
        &mut self,
        (x, y, height): (i32, i32, i32),
        width: i32,
        spots: &[Rect],
        pill: &Pill,
    ) {
        let theme = self.theme;
        look::round(self.c, rect(x, y, width, height), 3, theme.edge);
        let inside = rect(x + 1, y + 1, width - 2, height - 2);
        look::round(self.c, inside, 2, theme.window);
        for (i, r) in spots.iter().enumerate() {
            if i != pill.chosen() && r.contains_point(self.mouse) {
                look::round(self.c, *r, 2, theme.hover)
            }
        }
        let r = indicator(spots, pill.at(), y, height);
        look::round(self.c, r, 2, theme.lock);
        let r = rect(r.x() + 1, r.y() + 1, r.width() as i32 - 2, height - 6);
        look::round(self.c, r, 1, theme.lock_fill);
    }

    fn choice(&mut self, r: Rect, (icon, s, a): OptionLabel<'_>, chosen: bool) {
        let theme = self.theme;
        let color = if chosen { theme.on_lock } else { theme.ink };
        let width = measure(self.f, s, TEXT);
        let n = text_room(r, width, icon.is_some());
        let positions = contents(r, n, icon.is_some());
        if let (Some(icon), Some(at)) = (icon, positions.icon) {
            theme.icon(self.c, icon, at, color);
        }
        label(
            self.c,
            s,
            (positions.baseline, n + 4),
            (self.f, TEXT, color),
        );
        self.labels.mark(self.buttons.len(), s, chosen);
        self.buttons.push((r, a))
    }
    /// Options on a track with a pill on the chosen one. They are as wide as
    /// their words, or else as given. Returns the width of it all.
    pub(in crate::desktop::view) fn switch(
        &mut self,
        area: (i32, i32, i32),
        options: &[OptionLabel<'_>],
        each: Option<i32>,
        pill: &Pill,
    ) -> i32 {
        // These options change the layout of one player. They use body type,
        // including when a layout has an icon beside its name.
        let widths = options.iter().map(|(icon, s, _)| {
            let n = content_width(measure(self.f, s, TEXT), icon.is_some());
            each.unwrap_or(n + 2 * PADDING)
        });
        let (spots, width) = layout(area, widths);
        self.switch_track(area, width, &spots, pill);
        for (i, (&item, r)) in options.iter().zip(spots).enumerate() {
            self.choice(r, item, i == pill.chosen());
        }
        width
    }
}

#[test]
fn switch_hit_areas_and_pill_interpolate_unequal_widths() {
    let (spots, width) = layout((6, 29, 25), [71, 83, 94].into_iter());
    assert_eq!(width, 250);
    assert_eq!(
        spots,
        [
            rect(7, 30, 71, 23),
            rect(78, 30, 83, 23),
            rect(161, 30, 94, 23)
        ]
    );
    assert_eq!(indicator(&spots, 0., 29, 25), rect(8, 31, 69, 21));
    assert_eq!(indicator(&spots, 0.5, 29, 25), rect(44, 31, 75, 21));
    assert_eq!(indicator(&spots, 4., 29, 25), rect(162, 31, 92, 21));
}

#[test]
fn layout_labels_share_the_side_panel_baseline_and_balance_the_icon() {
    let font = crate::ui_type::regular().unwrap();
    assert_eq!(TEXT, 12.);
    for percent in zoom::SIZES {
        zoom::with(percent as f32 / 100., || {
            for name in ["Split", "Cinema", "Compact"] {
                let n = measure(&font, name, TEXT);
                let width = content_width(n, true) + 2 * PADDING;
                for extra in [0, 1, 12] {
                    let r = rect(7, 30, width + extra, 23);
                    let pos = contents(r, n, true);
                    let (x, y) = pos.icon.unwrap();
                    let left = x - ICON_BOX / 2 - r.x();
                    let right = r.right() - pos.baseline.0 - n;
                    assert!((left - right).abs() <= 1);
                    assert_eq!(y, 41);
                    assert_eq!(pos.baseline, (x + ICON_BOX / 2 + ICON_GAP, 46));
                }
            }
        });
    }
}

#[test]
fn text_only_choices_keep_their_original_center() {
    let pos = contents(rect(30, 40, 80, 24), 21, false);
    assert_eq!(pos.baseline, (60, 56));
    assert_eq!(pos.icon, None);
}

#[test]
fn long_caption_font_labels_fit_their_own_option() {
    for count in 2..=4 {
        let r = rect(207, 110, (248 - 2) / count, 30);
        let n = text_room(r, 1400, false);
        let (x, _) = contents(r, n, false).baseline;
        assert!(n > 0 && x > r.x());
        assert!(x + n + 4 < r.right());
        assert_eq!(text_room(r, 32, false), 32);
    }
}
