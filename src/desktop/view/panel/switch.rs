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

    fn choice(
        &mut self,
        (face, size): (&Font, f32),
        r: Rect,
        (icon, s, a): OptionLabel<'_>,
        chosen: bool,
    ) {
        let theme = self.theme;
        let color = if chosen { theme.on_lock } else { theme.ink };
        let n = measure(face, s, size);
        let mut x = r.center().x - n / 2;
        if let Some(icon) = icon {
            theme.icon(self.c, icon, (r.x() + 18, r.center().y), color);
            x = r.x() + 31
        }
        let y = r.center().y + 4;
        label(self.c, face, s, (x, y), size, color, n + 4);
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
        let view = options.iter().any(|v| matches!(v.2, Action::View(_)));
        let (face, size) = if view {
            (crate::ui_type::semibold(self.f), 15.)
        } else {
            (self.f, TEXT)
        };
        let widths = options.iter().map(|(icon, s, _)| {
            let n = measure(face, s, size) + if icon.is_some() { 42 } else { 24 };
            each.unwrap_or(n)
        });
        let (spots, width) = layout(area, widths);
        self.switch_track(area, width, &spots, pill);
        for (i, (&item, r)) in options.iter().zip(spots).enumerate() {
            self.choice((face, size), r, item, i == pill.chosen());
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
