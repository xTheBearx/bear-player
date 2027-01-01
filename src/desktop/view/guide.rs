//! Show the help tab beside the playing file, with its own text and scroll.
use super::*;
use Action::Manual as Read;
use look::tokens::{CONTROL_RADIUS, SCROLL_BAR, STATUS, TAB_ROW};
use manual::{Focus, Manual, Scrollbar, TOPICS, Target};

const SIDE: i32 = 260;
const MENU: i32 = 28;
const TOP: i32 = MENU + TAB_ROW;
const ROW: i32 = 24;
const SLIM: i32 = 6;
const TOPICS_Y: i32 = TOP + 54;

pub(super) fn draw(b: &mut Bar, p: &mut Player, size: (i32, i32)) {
    let (w, h) = size;
    let t = b.theme;
    fill(b.c, rect(0, 0, w, h), t.window);
    fill(b.c, rect(0, 0, w, MENU), t.chrome);
    fill(b.c, rect(0, TOP, SIDE, h - TOP), t.panel);
    fill(b.c, rect(SIDE, TOP, 1, h - TOP), t.edge);
    header(b, p);
    let state = &mut p.ui.manual;
    search(b, state);
    topics(b, state, h);
    article(b, state, size);
    fill(b.c, rect(0, h - STATUS, w, STATUS), t.chrome);
    fill(b.c, rect(0, h - STATUS, w, 1), t.edge);
    label(
        b.c,
        "Offline help",
        ((14, h - 11), 180),
        (b.f, TEXT, t.muted),
    );
    let x = w - measure(b.f, VERSION, TEXT) - 14;
    label(b.c, VERSION, ((x, h - 11), w - x), (b.f, TEXT, t.muted));
}

fn header(b: &mut Bar, p: &Player) {
    let t = b.theme;
    let mut x = 4;
    for (menu, name) in TITLES {
        let name = p.menu_title(menu, name);
        let width = measure(b.f, name, TEXT) + 18;
        let r = rect(x, 1, width, 26);
        clickable(b, r, Action::Menu(menu));
        label(b.c, name, ((x + 9, 18), width), (b.f, TEXT, t.ink));
        x += width;
    }
    let name = p.list.get(p.idx).map(|path| filename(path));
    let title = name.as_deref().unwrap_or("Player");
    let player = rect(0, MENU, 224, TAB_ROW);
    clickable(b, player, Read(Target::Player));
    let ink = if player.contains_point(b.mouse) {
        t.ink
    } else {
        t.muted
    };
    label(b.c, title, ((12, MENU + 18), 200), (b.f, TEXT, ink));
    tab(b, rect(224, MENU, 194, TAB_ROW), true);
}

pub(super) fn inactive(b: &mut Bar, ui: &Desktop, w: i32) {
    if ui.manual.open && w >= 760 {
        tab(b, rect(340, MENU, 194, TAB_ROW), false);
    }
}

fn tab(b: &mut Bar, r: Rect, active: bool) {
    let t = b.theme;
    clickable(b, r, Read(Target::Resume));
    if active {
        fill(b.c, r, t.chrome);
        fill(b.c, rect(r.x(), r.y(), r.width() as i32, 2), t.accent);
    }
    let at = (r.x() + 10, r.center().y + 5);
    let title = "How to use Bear Player";
    let ink = if active || r.contains_point(b.mouse) {
        t.ink
    } else {
        t.muted
    };
    label(b.c, title, (at, r.width() as i32 - 38), (b.f, TEXT, ink));
    let cross = rect(r.right() - 26, r.center().y - 12, 24, 24);
    b.cross(cross, Read(Target::Close));
}

fn clickable(b: &mut Bar, r: Rect, a: Action) {
    if r.contains_point(b.mouse) {
        fill(b.c, r, b.theme.hover);
    }
    b.buttons.push((r, a));
}

fn ring(b: &mut Bar, r: Rect) {
    let (w, h) = (r.width() as i32, r.height() as i32);
    let inner = rect(r.x() + 1, r.y() + 1, w - 2, h - 2);
    look::frame(b.c, r, b.theme.accent);
    look::frame(b.c, inner, b.theme.accent);
}

fn search(b: &mut Bar, state: &Manual) {
    let t = b.theme;
    let r = rect(12, TOP + 12, SIDE - 24, 30);
    fill(b.c, r, t.window);
    b.labels
        .focused(b.buttons.len(), state.focus == Focus::Search);
    b.buttons.push((r, Read(Target::Search)));
    look::frame(b.c, r, t.outline);
    if state.focus == Focus::Search {
        ring(b, r);
    }
    search_value(b, state);
}

fn search_value(b: &mut Bar, state: &Manual) {
    let t = b.theme;
    let mut text = state.query.as_str();
    let width = SIDE - 76;
    let at = (22, TOP + 32);
    if text.is_empty() {
        label(b.c, "Search help", (at, width), (b.f, TEXT, t.muted));
        return;
    }
    while measure(b.f, text, TEXT) > width {
        text = &text[text.chars().next().unwrap().len_utf8()..];
    }
    let len = measure(b.f, text, TEXT);
    if state.highlight {
        fill(b.c, rect(22, TOP + 18, len, 18), t.selection);
    } else if state.focus == Focus::Search {
        fill(b.c, rect(23 + len, TOP + 19, 1, 16), t.ink);
    }
    let ink = if state.highlight {
        t.on_selection
    } else {
        t.ink
    };
    label(b.c, text, (at, width), (b.f, TEXT, ink));
    b.cross(rect(SIDE - 40, TOP + 15, 24, 24), Read(Target::Clear));
}

fn topic_row(row: usize, overflow: bool) -> Rect {
    let width = if overflow { SIDE - SLIM } else { SIDE };
    rect(0, TOPICS_Y + ROW * row as i32, width, ROW)
}

fn topics(b: &mut Bar, state: &mut Manual, h: i32) {
    let t = b.theme;
    let height = (h - STATUS - TOPICS_Y).max(1);
    state.resize_topics((height / ROW).max(1) as usize);
    let overflow = state.topics.len() > state.topic_page;
    let items = state.topics.iter().enumerate().skip(state.topic_first);
    for (row, (index, &id)) in items.take(state.topic_page).enumerate() {
        let r = topic_row(row, overflow);
        let selected = index == state.selected;
        let title = TOPICS[id].title;
        b.labels.mark(b.buttons.len(), title, selected);
        let focused = selected && state.focus == Focus::Topics;
        b.labels.focused(b.buttons.len(), focused);
        clickable(b, r, Read(Target::Topic(index)));
        if selected {
            fill(b.c, r, t.selection);
        }
        if focused {
            ring(b, r);
        }
        let ink = if selected { t.on_selection } else { t.ink };
        label(b.c, title, ((12, r.y() + 16), SIDE - 30), (b.f, TEXT, ink));
    }
    let track = rect(SIDE - SLIM, TOPICS_Y, SLIM, height);
    scroll(b, state, track, true);
}

fn article(b: &mut Bar, state: &mut Manual, (w, h): (i32, i32)) {
    let height = h - TOP - STATUS;
    let panel = rect(SIDE + 2, TOP + 2, w - SIDE - 4, height - 4);
    b.labels
        .focused(b.buttons.len(), state.focus == Focus::Article);
    b.buttons.push((panel, Read(Target::Article)));
    if state.focus == Focus::Article {
        ring(b, panel);
    }
    let width = (w - SIDE - 64).clamp(1, 760);
    let area = rect(SIDE + 32, TOP + 16, width, height - 32);
    let Some(&id) = state.topics.get(state.selected) else {
        state.layout = None;
        state.lines.clear();
        state.page = 0;
        let text = "No matching topics. Try fewer words.";
        label(
            b.c,
            text,
            ((area.x(), area.y() + 22), width),
            (b.f, 16., b.theme.ink),
        );
        return;
    };
    render(b, state, id, area);
    let track = rect(w - SCROLL_BAR - 4, TOP + 4, SCROLL_BAR, height - 8);
    scroll(b, state, track, false);
}

fn render(b: &mut Bar, state: &mut Manual, id: usize, area: Rect) {
    let step = (26. * state.scale()).ceil() as i32;
    reflow(
        b.f,
        state,
        id,
        (
            area.width() as i32,
            (area.height() as i32 / step).max(1) as usize,
        ),
    );
    let baseline = area.y() + (20. * state.scale()).round() as i32;
    let visible = state.lines.iter().skip(state.first).take(state.page);
    for (index, (text, px)) in visible.enumerate() {
        let at = (area.x(), baseline + step * index as i32);
        label(
            b.c,
            text,
            (at, area.width() as i32),
            (b.f, *px, b.theme.ink),
        );
    }
}

fn reflow(f: &Font, state: &mut Manual, id: usize, (width, page): (i32, usize)) {
    let key = Some((id, width, zoom::get(), state.scale()));
    if state.layout != key {
        let old = state.lines.len().saturating_sub(state.page);
        state.layout = key;
        state.lines = layout(f, id, width, state.scale());
        // At the foot of a long article, keep the last line visible after zoom.
        let last = state.lines.len().saturating_sub(page);
        let position = state.first * last + old / 2;
        state.first = position.checked_div(old).unwrap_or(0);
    }
    state.page = page;
    state.first = state.first.min(state.lines.len().saturating_sub(page));
}

fn scroll(b: &mut Bar, s: &Manual, track: Rect, topics: bool) {
    let (first, page, len) = if topics {
        (s.topic_first, s.topic_page, s.topics.len())
    } else {
        (s.first, s.page, s.lines.len())
    };
    if let Some(thumb) = thumb_rect(track, first, page, len) {
        let bar = Scrollbar {
            track,
            thumb,
            topics,
        };
        look::round(b.c, thumb, CONTROL_RADIUS, b.theme.muted);
        b.buttons.push((track, Read(Target::Scroll(bar))));
    }
}

fn layout(f: &Font, id: usize, width: i32, scale: f32) -> Vec<(String, f32)> {
    let topic = &TOPICS[id];
    let line = |s: &str, px: f32| {
        let px = px * scale;
        wrap(f, s, px, width)
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .map(move |s| (s, px))
    };
    let mut lines = Vec::from_iter(line(topic.title, 20.));
    for block in topic.body.split("\n\n") {
        let (text, px) = match block.strip_prefix("### ") {
            Some(heading) => (heading, 16.),
            None => (block, 14.),
        };
        lines.push((String::new(), px * scale));
        if text.starts_with("- ") {
            for item in text.lines() {
                lines.extend(line(item.strip_prefix("- ").unwrap_or(item), px));
            }
        } else {
            lines.extend(line(&text.replace('\n', " "), px));
        }
    }
    lines
}

#[test]
fn choice_rows_reach_both_edges_and_exclude_only_the_scrollbar() {
    for overflow in [false, true] {
        let end = if overflow { SIDE - SLIM } else { SIDE };
        let r = topic_row(2, overflow);
        assert!(r.contains_point((0, r.y())));
        assert!(r.contains_point((end - 1, r.bottom() - 1)));
        assert!(!r.contains_point((end, r.y())));
        assert_eq!(r.bottom(), topic_row(3, overflow).y());
    }
}

#[test]
fn largest_article_wraps_title_and_body_at_fractional_display_zoom() {
    let font = crate::ui_type::regular().unwrap();
    let id = (0..TOPICS.len())
        .max_by_key(|&i| TOPICS[i].title.len())
        .unwrap();
    zoom::with(1.25, || {
        let lines = layout(&font, id, 280, 3.);
        assert!(lines.iter().filter(|(_, size)| *size == 60.).count() > 1);
        assert!(lines.iter().any(|(_, size)| *size == 42.));
        for (s, size) in lines {
            assert!(measure(&font, &s, size) <= 280, "{s}");
        }
        assert_eq!(zoom::get(), 1.25);
    });
}

#[test]
fn changing_text_size_reflows_without_losing_the_end_of_the_article() {
    let font = crate::ui_type::regular().unwrap();
    let mut guide = Manual::default();
    let id = TOPICS.len() - 1;
    reflow(&font, &mut guide, id, (370, 10));
    let normal = guide.lines.len();
    guide.scroll(isize::MAX);
    guide.wheel(8, true, Some(Target::Article));
    reflow(&font, &mut guide, id, (370, 3));
    assert!(guide.lines.len() > normal);
    assert_eq!(guide.first + guide.page, guide.lines.len());
    guide.key(K::Num0, sdl2::keyboard::Mod::RCTRLMOD);
    reflow(&font, &mut guide, id, (370, 10));
    assert_eq!(guide.lines.len(), normal);
    assert_eq!(guide.first + guide.page, normal);
    reflow(&font, &mut guide, id, (760, 1000));
    assert_eq!(guide.first, 0);
}
