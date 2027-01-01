//! Keep form actions and cancellation visible when the body scrolls.
use super::*;
use look::tokens::{MENU_ROW, SCROLL_BAR};
use menus::Row;

const INSET: i32 = look::tokens::DIALOG_MARGIN + 2;
const TITLE: i32 = look::tokens::DIALOG_TITLE + 4;
const FOOT: i32 = 46;
const EXTRAS: i32 = TITLE + INSET * 2 + FOOT;

struct Form {
    rows: Vec<Row>,
    submit: Option<Row>,
    cancel: Row,
}

fn primary(a: Action) -> bool {
    use Action::*;
    matches!(
        a,
        Connect(false)
            | Store(_)
            | Report
            | InstallUpdate
            | CheckUpdate
            | DownloadUpdate
            | ReleasePage
            | Playlist(playlist::Choice::Local)
            | Consent(_, false)
            | Repair(mend::Choice::BeginBatch(_) | mend::Choice::Cancel(_))
    )
}

fn caption(text: &str) -> &str {
    text.split("    ").next().unwrap_or(text).trim()
}

impl Form {
    fn new(menu: Menu, mut rows: Vec<Row>) -> Self {
        let at = rows.iter().rposition(|row| primary(row.1));
        let submit = at.map(|i| rows.remove(i));
        let close = rows.iter().position(|row| {
            matches!(row.1, Action::CancelDecoder(_) | Action::Hide)
                && matches!(caption(&row.0), "Cancel" | "Close")
        });
        let cancel = close.map_or_else(
            || {
                let verb = if submit.is_some() { "Cancel" } else { "Close" };
                (verb.into(), dismiss_action(menu), false)
            },
            |i| rows.remove(i),
        );
        Self {
            rows,
            submit,
            cancel,
        }
    }

    fn footer(&self, b: &mut Bar, area: Rect) {
        let right = area.right() - INSET;
        let top = area.bottom() - INSET - 28;
        let x = right - 86;
        let line = rect(area.x() + INSET, top - 9, right - area.x() - INSET, 1);
        fill(b.c, line, b.theme.edge);
        let close = rect(x, top, 86, 28);
        b.button(close, caption(&self.cancel.0), self.cancel.1, false);
        if let Some((title, action, _)) = &self.submit {
            let name = caption(title);
            let w = (measure(b.f, name, TEXT) + 20).clamp(86, 270);
            b.primary(rect(x - w - 6, top, w, 28), name, *action);
        }
    }
}

type Size = (i32, i32);

pub(super) fn show(b: &mut Bar, p: &mut Player, rows: Vec<Row>, size: Size) {
    let Some(menu) = p.ui.menu else {
        return;
    };
    let Some(title) = dialog_name(menu) else {
        return;
    };
    let form = Form::new(menu, rows);
    b.labels.clear();
    b.buttons.clear();
    if batch(b, &mut p.ui, &form, size) {
        return;
    }
    let page = visible(b, p, menu, (&form.rows, size.1));
    let (first, count) = (page.first, page.count);
    let area = layout(size, body_height(&page, size.1));
    b.dialog(area, title, dismiss_action(menu));
    let body = inside(area);
    b.sheet_body(body, page, p);
    form.footer(b, area);
    let beside = flyout::child(b, p, body, size);
    p.ui.beside.areas = Some((body, beside));
    p.ui.long = count < form.rows.len();
    p.ui.reveal = false;
    p.ui.page = first;
}

fn inside(area: Rect) -> Rect {
    rect(
        area.x() + INSET,
        area.y() + TITLE + INSET,
        area.width() as i32 - 2 * INSET,
        area.height() as i32 - EXTRAS,
    )
}

// Reserve the viewport while scrolling, even when a heading or separator
// at the page boundary changes the combined height of the visible rows.
fn body_height(page: &flyout::Page<'_>, h: i32) -> i32 {
    if page.count < page.items.len() {
        (h - EXTRAS - 16).max(page.height())
    } else {
        page.height()
    }
}

fn visible<'a>(
    b: &mut Bar,
    p: &mut Player,
    menu: Menu,
    (rows, h): (&'a [Row], i32),
) -> flyout::Page<'a> {
    let nav = &mut p.ui.beside.nav;
    nav.owner = Some(menu);
    nav.parent.update(rows);
    if nav.keyboard {
        b.mouse = (-1, -1);
    }
    let room = h - EXTRAS - 24;
    let cursor = nav.parent.index;
    let (first, count) = flyout::visible(rows, room, p.ui.page, cursor);
    flyout::Page {
        items: rows,
        first,
        count,
        cursor,
    }
}

fn layout((w, h): (i32, i32), content: i32) -> Rect {
    let width = (w - 16).min(472);
    let height = content + EXTRAS;
    rect((w - width) / 2, (h - height) / 2, width, height)
}

// Batch paths can number in the thousands. Only convert visible names to
// strings and keep the repair confirmation tied to the original snapshot.
struct Batch<'a> {
    notes: &'a [Row],
    files: &'a [PathBuf],
    first: usize,
    count: usize,
}

impl<'a> Batch<'a> {
    fn new(notes: &'a [Row], files: &'a [PathBuf], start: usize, h: i32) -> Self {
        let total = notes.len() + files.len();
        let room = ((h - EXTRAS - 24) / MENU_ROW).max(1) as usize;
        let count = room.min(total);
        let first = start.min(total - count);
        Self {
            notes,
            files,
            first,
            count,
        }
    }

    fn total(&self) -> usize {
        self.notes.len() + self.files.len()
    }

    fn draw(&self, b: &mut Bar, body: Rect) {
        look::frame(b.c, body, b.theme.edge);
        let bar = rect(
            body.right() - SCROLL_BAR - 1,
            body.y() + 4,
            SCROLL_BAR,
            body.height() as i32 - 8,
        );
        for n in 0..self.count {
            let y = bar.y() + n as i32 * MENU_ROW;
            let row = rect(body.x() + 8, y, bar.x() - body.x() - 12, MENU_ROW);
            self.line(b, row, self.first + n);
        }
        b.scrollbar(bar, self.first, self.count, self.total());
    }

    fn line(&self, b: &mut Bar, r: Rect, index: usize) {
        let (name, face, ink) = if let Some(note) = self.notes.get(index) {
            (note.0.clone(), b.f, b.theme.ink)
        } else {
            let i = index - self.notes.len();
            let file = filename(&self.files[i]);
            let text = format!("{}   {file}", i + 1);
            (text, crate::ui_type::mono(b.f), b.theme.name)
        };
        b.labels.note(r, &name);
        let at = (r.x(), r.center().y + 4);
        label(b.c, &name, (at, r.width() as i32), (face, TEXT, ink));
    }
}

fn batch(b: &mut Bar, ui: &mut Desktop, form: &Form, size: Size) -> bool {
    let Some(menu @ Menu::Hevc(mend::Prompt::Batch(id))) = ui.menu else {
        return false;
    };
    let Some(plan) = ui.mend.plan.as_ref().filter(|v| v.id == id) else {
        return false;
    };
    let page = Batch::new(&form.rows, &plan.files, ui.page, size.1);
    let area = layout(size, 8 + page.count as i32 * MENU_ROW);
    b.dialog(area, "Repair", dismiss_action(menu));
    let body = inside(area);
    page.draw(b, body);
    form.footer(b, area);
    ui.beside.nav.owner = Some(menu);
    ui.beside.nav.parent.update(&[]);
    ui.beside.areas = Some((body, None));
    ui.long = page.count < page.total();
    ui.reveal = false;
    ui.page = page.first;
    true
}

#[test]
fn keep_a_safe_cancel_and_preserve_alternate_actions() {
    let rows = vec![
        ("Network address".into(), Action::Keep, false),
        ("Open    Enter".into(), Action::Connect(false), false),
        ("Live radio".into(), Action::Connect(true), false),
        ("Cancel    Esc".into(), Action::Hide, false),
    ];
    let form = Form::new(Menu::Network, rows);
    assert!(matches!(form.cancel.1, Action::Hide));
    assert_eq!(form.rows.len(), 2);
    assert!(matches!(form.rows[1].1, Action::Connect(true)));
    assert!(matches!(form.submit.unwrap().1, Action::Connect(false)));
    assert_eq!(caption(&form.cancel.0), "Cancel");
    let area = layout((860, 480), 480 - EXTRAS - 16);
    assert_eq!(area.bottom(), 472);
}

#[test]
fn decoder_dialog_never_promotes_a_session_grant() {
    let grant = ("Session".into(), Action::Consent(4, true), false);
    let form = Form::new(Menu::Decoder(4), vec![grant]);
    assert!(form.submit.is_none());
    assert!(matches!(form.cancel.1, Action::CancelDecoder(4)));
}

#[test]
fn scrolling_mixed_height_content_keeps_the_footer_fixed() {
    for h in [480, 680] {
        let mut items = vec![("file".into(), Action::Saved(0), false); 64];
        items[1] = ("Heading".into(), Action::Keep, false);
        items[2] = (String::new(), Action::Keep, false);
        let bounds = |start| {
            let (first, count) = flyout::visible(&items, h - EXTRAS - 24, start, None);
            let page = flyout::Page {
                items: &items,
                first,
                count,
                cursor: None,
            };
            let area = layout((860, h), body_height(&page, h));
            assert!(inside(area).height() as i32 >= page.height());
            assert!(area.bottom() <= h - 8);
            area
        };
        assert_eq!(bounds(0), bounds(1));
        assert_eq!(bounds(0), bounds(usize::MAX));
    }
}

#[test]
fn batch_pages_never_render_files_outside_the_visible_window() {
    let files = vec![PathBuf::from("clip.mkv"); 10000];
    let notes = vec![("Plan".into(), Action::Keep, false); 4];
    let top = Batch::new(&notes, &files, 0, 480);
    assert_eq!((top.first, top.count), (0, 14));
    let last = Batch::new(&notes, &files, usize::MAX, 480);
    assert_eq!(last.count, top.count);
    assert_eq!(last.first + last.count, 10004);
}

#[test]
fn cancellation_stays_in_the_activity_footer_when_reports_accumulate() {
    let cancel = Action::Repair(mend::Choice::Cancel(17));
    let mut rows = vec![("Cancel repair".to_owned(), cancel, false)];
    rows.extend(vec![("Report".into(), Action::Keep, false); 128]);
    rows.push(("Close    Esc".into(), Action::Hide, false));
    let menu = Menu::Hevc(mend::Prompt::Activity(0));
    let form = Form::new(menu, rows);
    assert!(matches!(
        form.submit.unwrap().1,
        Action::Repair(mend::Choice::Cancel(17))
    ));
    assert!(matches!(form.cancel.1, Action::Hide));
    assert_eq!(form.rows.len(), 128);
}
