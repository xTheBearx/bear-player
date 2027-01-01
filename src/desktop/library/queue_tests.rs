//! Exercise queue tabs, side menus, bookmark history and unsaved exits.
use super::*;

/// The title row of the queue and its menus, as a person uses them.
pub(in crate::desktop) fn exercise(
    p: &mut Player,
    c: &mut WindowCanvas,
    font: &Font,
    files: Vec<PathBuf>,
) {
    let queue = Queue {
        font,
        files: &files,
    };
    queue.switch_tabs(p, c);
    queue.close_hidden(p, c);
    side_menus(p, c, font);
    queue.filter_and_append(p, c);
    check_exit(p, &files, c);
    queue_history(p, c, &files);
}

struct Queue<'a> {
    font: &'a Font,
    files: &'a [PathBuf],
}

fn press(
    player: &mut Player,
    canvas: &mut WindowCanvas,
    font: &Font,
    wanted: &dyn Fn(&Action) -> bool,
) {
    player.point(Instant::now());
    view::draw(canvas, font, player).unwrap();
    let area = player
        .ui
        .buttons
        .iter()
        .rev()
        .find(|b| wanted(&b.1))
        .unwrap()
        .0;
    let action = player.hit(area.center().x, area.center().y).unwrap();
    assert!(wanted(&action));
    player.action(action, canvas).unwrap()
}

fn menu(m: Menu) -> impl Fn(&Action) -> bool {
    move |a| matches!(a, Action::Menu(v) if *v == m)
}

impl Queue<'_> {
    fn remove_other_files(&self, p: &mut Player, c: &mut WindowCanvas) -> f64 {
        let (font, files) = (self.font, self.files);
        p.ingest(files.to_vec(), true);
        p.wait_ready();
        p.action(Action::Track(1), c).unwrap();
        p.wait_ready();
        p.seek(0.01);
        p.wait_ready();
        // Another file goes, and the player does not notice.
        let pos = p.pos;
        press(p, c, font, &|a| matches!(a, Action::Drop(0)));
        let kept = p.list == files[1..] && p.idx == 0;
        assert!(kept && p.pos == pos && p.media.is_some());
        press(p, c, font, &|a| matches!(a, Action::Drop(1)));
        assert!(p.list == files[1..2] && p.idx == 0 && p.pos == pos);

        pos
    }

    fn switch_tabs(&self, p: &mut Player, c: &mut WindowCanvas) {
        let (font, files) = (self.font, self.files);
        let pos = self.remove_other_files(p, c);
        // A new queue, and the way back.
        press(p, c, font, &menu(Menu::Tabs));
        press(p, c, font, &|a| matches!(a, Action::Tab(None)));
        assert!(p.list.is_empty() && p.media.is_none());
        view::draw(c, font, p).unwrap();
        assert_eq!(p.ui.lib.tabs(0), [("Queue 1", 1), ("Queue 2", 0)]);
        p.ingest(files.to_vec(), false);
        p.wait_ready();
        press(p, c, font, &menu(Menu::Tabs));
        press(p, c, font, &|a| matches!(a, Action::Tab(Some(0))));
        p.wait_ready();
        assert!(p.list == files[1..2] && p.ui.lib.title() == "Queue 1");
        assert!(p.ui.history.file.is_none());
        assert_eq!(p.pos, pos, "private queues must resume without history");
        p.action(p.shortcut(K::Tab, sdl2::keyboard::Mod::LCTRLMOD), c)
            .unwrap();
        p.wait_ready();
        assert!(p.list == files && p.ui.lib.place() == 1);
    }

    fn close_hidden(&self, p: &mut Player, c: &mut WindowCanvas) {
        let (font, files) = (self.font, self.files);
        // Closing one that is not shown changes nothing else. Its name is free.
        press(p, c, font, &menu(Menu::Tabs));
        press(p, c, font, &|a| matches!(a, Action::CloseTab(0)));
        assert_eq!(p.ui.menu, Some(Menu::Unsaved));
        p.action(Action::Hide, c).unwrap();
        assert_eq!(p.ui.lib.place(), 1);
        p.action(Action::CloseTab(0), c).unwrap();
        p.action(Action::Resolve(Decision::Discard), c).unwrap();
        assert!(p.list == files && p.media.is_some() && p.ui.lib.place() == 0);
        p.switch_tab(None);
        let tabs = p.ui.lib.tabs(0);
        assert_eq!(tabs, [("Queue 2", files.len()), ("Queue 1", 0)]);
        close_importing_tab(p, files);
        p.wait_ready();
        assert!(p.list == files && p.ui.lib.title() == "Queue 2");
        p.close_tab(0);
        assert!(p.list == files && p.msg == "Keep one queue open");
    }

    fn filter_and_append(&self, p: &mut Player, c: &mut WindowCanvas) {
        let (font, files) = (self.font, self.files);
        // The filter, and an address for the end of the queue.
        p.action(Action::Filter(1), c).unwrap();
        view::draw(c, font, p).unwrap();
        assert!(!p.ui.buttons.iter().any(|b| matches!(b.1, Action::Track(_))));
        p.action(Action::Filter(0), c).unwrap();
        press(p, c, font, &menu(Menu::AddTo));
        press(p, c, font, &|a| matches!(a, Action::AddAddress));
        view::draw(c, font, p).unwrap();
        p.ui.url = "http://127.0.0.1:9/a.mp3".into();
        p.action(Action::Connect(false), c).unwrap();
        p.drain_storage().unwrap();
        let n = files.len();
        assert!(p.list.len() == n + 1 && p.list[..n] == files[..]);
        p.action(Action::Menu(Menu::Network), c).unwrap();
        assert!(!p.ui.append);
        p.action(Action::Hide, c).unwrap();
    }
}

fn side_menus(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    use dials::Side::{Marks, Saved, Sort};
    // The menus beside the menu of the queue, also in the lowest window.
    let size = c.window().size();
    for (w, h) in [size, (860, 480)] {
        c.window_mut().set_size(w, h).unwrap();
        for layout in [Layout::Split, Layout::Compact, Layout::Cinema] {
            p.action(Action::View(layout), c).unwrap();
            for side in [Sort, Saved, Marks] {
                p.action(Action::Hide, c).unwrap();
                p.action(Action::Menu(Menu::Library), c).unwrap();
                press(
                    p,
                    c,
                    font,
                    &|a| matches!(a, Action::Beside(s) if *s == side),
                );
                view::draw(c, font, p).unwrap();
                assert!(!p.ui.long);
                let window = Rect::new(0, 0, w, h);
                let (area, beside) = p.ui.beside.areas.unwrap();
                let inside = window.contains_rect(area);
                assert!(inside && window.contains_rect(beside.unwrap()));
            }
            p.action(Action::Hide, c).unwrap();
        }
    }
    c.window_mut().set_size(size.0, size.1).unwrap();
    p.action(Action::View(Layout::Split), c).unwrap();
}

fn queue_history(p: &mut Player, c: &mut WindowCanvas, files: &[PathBuf]) {
    // Path-based history must not leak a seek into a different queue.
    let dir = tempfile::tempdir().unwrap();
    p.ui.history.file = Some(dir.path().join("history.txt"));
    p.ingest(vec![files[1].clone()], true);
    p.wait_ready();
    p.seek(3.5);

    store_bookmarks(p, c);
    p.switch_tab(None);
    p.ingest(vec![files[1].clone()], true);
    p.wait_ready();
    p.seek(8.25);
    resume_bookmark(p, c);
    p.seek(8.25);
    p.switch_tab(Some(0));
    p.wait_ready();
    assert_eq!(p.pos, 3.5);
    // Switch away and back before the worker's result is applied.
    p.switch_tab(Some(1));
    p.switch_tab(Some(0));
    p.switch_tab(Some(1));
    p.wait_ready();
    assert_eq!(p.pos, 8.25);

    verify_scroll(p, files);
    p.ui.history.file = None;
}

fn store_bookmarks(p: &mut Player, c: &mut WindowCanvas) {
    // The Ctrl+B shortcut can be used before the bookmarks menu is opened.
    for name in ["Previous session", "Now"] {
        p.ui.lib = Library::default();
        p.action(p.shortcut(K::B, sdl2::keyboard::Mod::LCTRLMOD), c)
            .unwrap();
        assert!(p.ui.menu == Some(Menu::Bookmark));
        p.ui.lib.input = name.into();
        p.action(Action::Store(true), c).unwrap();
    }
    p.discover();
    p.drain_storage().unwrap();
    assert_eq!(p.ui.lib.marks.len(), 2);
    assert_eq!(p.ui.lib.marks[1].0, "Previous session");
}

fn verify_scroll(p: &mut Player, files: &[PathBuf]) {
    // Only the user scrolls the list, whichever file begins to play.
    p.list = vec![files[1].clone(); 60];
    p.ui.offset = 7;
    p.load(30);
    p.wait_ready();
    assert_eq!((p.idx, p.ui.offset), (30, 7));
    p.switch_tab(Some(0));
    p.wait_ready();
    assert_eq!(p.ui.offset, 0);
    p.switch_tab(Some(1));
    p.wait_ready();
    assert_eq!((p.idx, p.ui.offset), (30, 7));
}

fn resume_bookmark(p: &mut Player, c: &mut WindowCanvas) {
    // Carry a bookmark through both the worker and a replacement prompt.
    p.record_edit();
    p.action(Action::Mark(1), c).unwrap();
    assert_eq!(p.ui.lib.pending, None);
    p.drain_storage().unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Unsaved));
    p.action(Action::Resolve(Decision::Discard), c).unwrap();
    p.wait_ready();
    assert_eq!(p.pos, 3.5);
}

fn close_importing_tab(p: &mut Player, files: &[PathBuf]) {
    // No event loop tick between submission and close. Even a finished
    // worker must not deliver to the tab that replaces this one.
    p.ingest(vec![files[0].clone()], true);
    p.ingest(vec![files[2].clone()], false);
    let (tx, answer) = std::sync::mpsc::channel();
    p.ui.asking = Some(Asking {
        target: p.ui.lib.save_target(),
        dialog: Dialog::Add,
        answer,
        list: vec![],
        file: None,
    });
    p.close_tab(1);
    tx.send(Ok(vec![files[0].clone()])).unwrap();
    p.answer();
    p.drain_storage().unwrap();
    assert_eq!(p.list, files);
}

fn check_exit(p: &mut Player, files: &[PathBuf], c: &mut WindowCanvas) {
    let old = p.list.clone();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("pending.m3u");
    fs::write(&source, "https://example.invalid/music.mp3\n").unwrap();
    p.ingest(vec![source], false);
    assert!(!p.confirm_exit(true));
    p.drain_storage().unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Unsaved));
    assert!(p.ui.pending_playlist.is_none());
    p.action(Action::Hide, c).unwrap();
    p.drain_storage().unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Playlist));
    p.action(Action::Hide, c).unwrap();
    assert!(!p.confirm_exit(false));
    assert_eq!(p.ui.menu, Some(Menu::Unsaved));
    p.save_cancelled();
    assert_eq!(p.list, old);
    p.revision(false);
    assert_eq!(p.list, files);
    p.revision(true);
    assert_eq!(p.list, old);
    p.playlist_saved();
    assert!(p.confirm_exit(false));
}
