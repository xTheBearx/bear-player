//! Place a single child menu against its parent and scroll the two separately.

use super::*;
use controls::tall;
use menus::Row;

pub(super) fn height(items: &[Row]) -> i32 {
    8 + items
        .iter()
        .enumerate()
        .map(|(i, row)| tall(row, i == 0))
        .sum::<i32>()
}

/// Scroll to the selection, then fill any gap left by resizing or filtering.
pub(super) fn visible(
    items: &[Row],
    room: i32,
    start: usize,
    focus: Option<usize>,
) -> (usize, usize) {
    let cost = |i| tall(&items[i], i == 0);
    let mut from = reveal(items, room, start, focus);
    let mut left = room;
    let mut end = from;
    while end < items.len() && (end == from || left >= cost(end)) {
        left -= cost(end);
        end += 1;
    }
    if end == items.len() {
        while from > 0 && left >= cost(from - 1) {
            left -= cost(from - 1);
            from -= 1;
        }
    }
    (from, (end - from).max(1))
}

fn reveal(items: &[Row], room: i32, at: usize, focus: Option<usize>) -> usize {
    let mut from = at.min(items.len().saturating_sub(1));
    let cost = |i| tall(&items[i], i == 0);
    if let Some(at) = focus.filter(|i| *i < items.len()) {
        from = from.min(at);
        let mut remaining = room - cost(at);
        for i in (from..at).rev() {
            remaining -= cost(i);
            if remaining < 0 {
                from = i + 1;
                break;
            }
        }
    }
    from
}

pub(super) struct Page<'a> {
    pub items: &'a [Row],
    pub first: usize,
    pub count: usize,
    pub cursor: Option<usize>,
}

impl Page<'_> {
    pub fn rows(&self) -> &[Row] {
        let end = (self.first + self.count).min(self.items.len());
        &self.items[self.first..end]
    }

    pub fn height(&self) -> i32 {
        let rows = self.rows().iter().enumerate();
        8 + rows
            .map(|(i, row)| tall(row, self.first + i == 0))
            .sum::<i32>()
    }
}

fn position(parent: Rect, size: (i32, i32), want: i32) -> (i32, i32) {
    let left = parent.x();
    let right = size.0 - parent.right();
    let wide = want.min(right.max(left)).max(1);
    if right >= wide {
        (parent.right() - 1, wide)
    } else {
        (left + 1 - wide, wide)
    }
}

type Size = (i32, i32);

fn anchor(b: &Bar, parent: Rect, side: dials::Side) -> Option<i32> {
    let hit = b.buttons.iter().rev().find(|(r, a)| {
        let owner = matches!(a, Action::Beside(s) if *s == side);
        parent.contains_rect(*r) && owner
    });
    hit.map(|(r, _)| r.y() - 5)
}

type Area = Option<Rect>;

pub(super) fn child(b: &mut Bar, p: &mut Player, r: Rect, size: Size) -> Area {
    let side = p.ui.beside.open?;
    let Some(top) = anchor(b, r, side) else {
        p.ui.beside.select(None);
        return None;
    };
    let rows = menus::side_rows(side, p, b);
    if rows.is_empty() {
        p.ui.beside.select(None);
        return None;
    }
    let nav = &mut p.ui.beside.nav;
    nav.child.update(&rows);
    let cursor = nav.child.index;
    let (first, count) = visible(&rows, size.1 - 24, nav.first, cursor);
    nav.first = first;
    let page = Page {
        items: &rows,
        first,
        count,
        cursor,
    };
    let y = top.min(size.1 - 8 - page.height()).max(4);
    let narrow = matches!(side, dials::Side::Choice(_) | dials::Side::Pages);
    let (x, w) = position(r, size, if narrow { 208 } else { 290 });
    Some(b.sheet((x, y, w), page, p))
}

#[test]
fn narrow_screens_flip_and_constrain_the_list() {
    for x in [0, 264, 431, 542] {
        let parent = rect(x, 28, 318, 420);
        let (left, wide) = position(parent, (860, 480), 290);
        assert!(left >= 0 && left + wide <= 860);
        assert!(left + wide <= x + 1 || left >= parent.right() - 1);
    }
}

#[test]
fn long_lists_follow_focus_then_clamp_after_a_device_disappears() {
    let rows = vec![(String::new(), Action::Hide, false); 100];
    assert_eq!(visible(&rows, 78, 0, Some(88)), (86, 3));
    assert_eq!(visible(&rows, 78, 86, Some(0)), (0, 3));
    assert_eq!(visible(&rows[..5], 78, usize::MAX, None), (2, 3));
}
