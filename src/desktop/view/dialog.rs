//! Keep form actions and cancellation visible when the body scrolls.
use super::*;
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
            | Repair(mend::Choice::BeginBatch(_))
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
    let (first, count, cursor) = visible(b, p, menu, (&form.rows, size.1));
    let page = flyout::Page {
        items: &form.rows,
        first,
        count,
        cursor,
    };
    let area = layout(size, page.height());
    b.labels.clear();
    b.buttons.clear();
    b.dialog(area, title, dismiss_action(menu));
    let width = area.width() as i32 - 2 * INSET;
    let origin = (area.x() + INSET, area.y() + TITLE + INSET, width);
    let body = b.sheet(origin, page, p);
    form.footer(b, area);
    let beside = flyout::child(b, p, body, size);
    p.ui.beside.areas = Some((body, beside));
    p.ui.long = count < form.rows.len();
    p.ui.reveal = false;
    p.ui.page = first;
}

fn visible(
    b: &mut Bar,
    p: &mut Player,
    menu: Menu,
    (rows, h): (&[Row], i32),
) -> (usize, usize, Option<usize>) {
    let nav = &mut p.ui.beside.nav;
    nav.owner = Some(menu);
    nav.parent.update(rows);
    if nav.keyboard {
        b.mouse = (-1, -1);
    }
    let room = h - EXTRAS - 24;
    let cursor = nav.parent.index;
    let (first, count) = flyout::visible(rows, room, p.ui.page, cursor);
    (first, count, cursor)
}

fn layout((w, h): (i32, i32), content: i32) -> Rect {
    let width = (w - 16).min(472);
    let height = content + EXTRAS;
    rect((w - width) / 2, (h - height) / 2, width, height)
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
