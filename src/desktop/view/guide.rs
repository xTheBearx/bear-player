//! Show the help tab beside the playing file, with its own text and scroll.
use super::*;
use Action::Manual as Read;
use look::tokens::{STATUS, TAB_ROW};
use manual::{Focus, Manual, TOPICS, Target};

const SIDE: i32 = 260;
const MENU: i32 = 28;
const TOP: i32 = MENU + TAB_ROW;
const LINE: i32 = 22;

pub(super) fn draw(b: &mut Bar, p: &mut Player, size: (i32, i32)) {
    let (w, h) = size;
    let t = b.theme;
    fill(b.c, rect(0, 0, w, h), t.window);
    fill(b.c, rect(0, 0, w, MENU), t.chrome);
    fill(b.c, rect(0, TOP, SIDE, h - TOP), t.panel);
    fill(b.c, rect(SIDE - 1, TOP, 1, h - TOP), t.edge);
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

fn topics(b: &mut Bar, state: &Manual, h: i32) {
    let t = b.theme;
    let count = ((h - TOP - 88) / 28).max(1) as usize;
    let first = (state.selected + 1).saturating_sub(count);
    let visible = state.topics.iter().enumerate().skip(first).take(count);
    for (row, (index, &id)) in visible.enumerate() {
        let y = TOP + 54 + 28 * row as i32;
        let r = rect(8, y, SIDE - 16, 28);
        let selected = index == state.selected;
        let title = TOPICS[id].title;
        b.labels.mark(b.buttons.len(), title, selected);
        let focused = selected && state.focus == Focus::Topics;
        b.labels.focused(b.buttons.len(), focused);
        clickable(b, r, Read(Target::Topic(index)));
        if index == state.selected {
            fill(b.c, r, t.selection);
            if state.focus == Focus::Topics {
                ring(b, r);
            }
        }
        let ink = if selected { t.on_selection } else { t.ink };
        label(b.c, title, ((18, y + 18), SIDE - 36), (b.f, TEXT, ink));
    }
    let track = rect(SIDE - 7, TOP + 54, 6, h - TOP - 88);
    b.scrollbar(track, first, count, state.topics.len());
}

fn article(b: &mut Bar, state: &mut Manual, (w, h): (i32, i32)) {
    let t = b.theme;
    let width = (w - SIDE - 64).clamp(60, 760);
    let panel = rect(SIDE + 2, TOP + 2, w - SIDE - 4, h - TOP - 36);
    b.labels
        .focused(b.buttons.len(), state.focus == Focus::Article);
    b.buttons.push((panel, Read(Target::Article)));
    if state.focus == Focus::Article {
        ring(b, panel);
    }
    let at = (SIDE + 32, TOP + 40);
    let Some(id) = state.topics.get(state.selected) else {
        let text = "No matching topics. Try fewer words.";
        label(b.c, text, (at, width), (b.f, 16., t.ink));
        return;
    };
    let topic = &TOPICS[*id];
    label(b.c, topic.title, (at, width), (b.f, 20., t.ink));
    render(b, state, *id, (width, h));
    scroll(b, state, rect(w - 16, TOP + 60, 12, h - TOP - 96));
}

fn render(b: &mut Bar, state: &mut Manual, id: usize, (width, h): (i32, i32)) {
    let t = b.theme;
    let key = Some((id, width, zoom::get()));
    if state.layout != key {
        state.layout = key;
        state.lines = layout(b.f, TOPICS[id].body, width);
    }
    let lines = &state.lines;
    state.page = ((h - TOP - 102) / LINE).max(1) as usize;
    state.first = state.first.min(lines.len().saturating_sub(state.page));
    let visible = lines.iter().skip(state.first).take(state.page);
    for (index, (text, px)) in visible.enumerate() {
        let at = (SIDE + 32, TOP + 78 + LINE * index as i32);
        label(b.c, text, (at, width), (b.f, *px, t.ink));
    }
}

fn scroll(b: &mut Bar, state: &Manual, track: Rect) {
    if state.page < state.lines.len() {
        b.scrollbar(track, state.first, state.page, state.lines.len());
        b.buttons.push((track, Read(Target::Scroll(track))));
    }
}

fn layout(f: &Font, body: &str, width: i32) -> Vec<(String, f32)> {
    let mut lines = vec![];
    for block in body.split("\n\n") {
        let (text, px) = match block.strip_prefix("### ") {
            Some(heading) => (heading, 16.),
            None => (block, 14.),
        };
        let line = |s: &str| {
            let rows = wrap(f, s, px, width);
            rows.into_iter().map(move |s| (s, px))
        };
        if text.starts_with("- ") {
            for item in text.lines() {
                lines.extend(line(item.strip_prefix("- ").unwrap_or(item)));
            }
        } else {
            let text = text.replace('\n', " ");
            lines.extend(line(&text));
        }
        lines.push((String::new(), px));
    }
    lines
}
