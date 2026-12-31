//! Show open queues directly. Keep the active tab in view even at minimum size.
use super::*;
use look::tokens::TAB_ROW;

const WIDTH: i32 = 156;
const TOP: i32 = 56;

fn range(w: i32, count: usize, chosen: usize) -> std::ops::Range<usize> {
    let capacity = ((w - 40) / WIDTH).max(1) as usize;
    let start = chosen
        .saturating_sub(capacity - 1)
        .min(count.saturating_sub(capacity));
    start..count.min(start + capacity)
}

pub(super) fn draw(b: &mut Bar, p: &Player, w: i32) {
    let all = p.ui.lib.tabs(p.list.len());
    if all.len() < 2 {
        return;
    }
    let chosen = p.ui.lib.place();
    let visible = range(w, all.len(), chosen);
    let t = b.theme;
    fill(b.c, rect(0, TOP, w, TAB_ROW), t.window);
    if visible.len() < all.len() {
        let more = rect(w - 36, TOP, 36, TAB_ROW);
        b.button(more, "»", Action::Menu(Menu::Tabs), false);
    }
    for (slot, index) in visible.enumerate() {
        let x = slot as i32 * WIDTH;
        let area = rect(x, TOP, WIDTH, TAB_ROW);
        let active = chosen == index;
        let ink = if active || area.contains_point(b.mouse) {
            t.ink
        } else {
            t.muted
        };
        if active {
            fill(b.c, area, t.chrome);
            fill(b.c, rect(x, TOP, WIDTH, 2), t.accent);
        } else if area.contains_point(b.mouse) {
            fill(b.c, area, t.hover);
        }
        label(
            b.c,
            b.f,
            all[index].0,
            (x + 9, TOP + 18),
            TEXT,
            ink,
            WIDTH - 40,
        );
        b.buttons.push((area, Action::Tab(Some(index))));
        let close = rect(area.right() - 26, TOP + 2, 24, TAB_ROW - 4);
        b.cross(close, Action::CloseTab(index));
    }
}

#[test]
fn active_tab_remains_reachable_even_with_many_open_queues() {
    for w in [440, 860, 940, 1920] {
        for index in [0, 1, 19, 198, 199] {
            let visible = range(w, 200, index);
            assert!(visible.contains(&index));
            assert!(visible.len() as i32 * WIDTH + 36 <= w);
        }
    }
}
