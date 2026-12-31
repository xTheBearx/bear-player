//! Keep playlist addresses outside the playback queue until the user chooses.
//! Even a track far down the queue could otherwise be opened by preloading.
use super::*;
use bear_player::{network::remote, system::needs_consent};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Choice {
    Local,
    Allow,
}

/// One import, containing exactly what was read. Never reopen a playlist to
/// apply a decision, since its contents could have changed in the meantime.
pub(super) struct Pending {
    pub files: Vec<PathBuf>,
    pub captions: Vec<PathBuf>,
    pub saved: Option<library::Saved>,
    pub replace: bool,
    pub position: Option<f64>,
    // Indices, so files supplied directly aren't mistaken for playlist URLs.
    external: Vec<usize>,
}

impl Pending {
    pub fn new(replace: bool) -> Self {
        Self {
            files: vec![],
            captions: vec![],
            saved: None,
            replace,
            position: None,
            external: vec![],
        }
    }
    pub fn extend(&mut self, source: &Path, entries: Vec<PathBuf>) {
        for entry in entries {
            if remote(&entry) || needs_consent(&entry, source) {
                self.external.push(self.files.len());
            }
            self.files.push(entry)
        }
    }
    pub(super) fn append(&mut self, mut next: Self) {
        let offset = self.files.len();
        self.external
            .extend(next.external.into_iter().map(|i| i + offset));
        self.files.append(&mut next.files);
        self.captions.append(&mut next.captions);
    }

    pub fn has_local(&self) -> bool {
        self.files.len() > self.external.len() || !self.captions.is_empty()
    }
    pub fn description(&self) -> String {
        let count = self.external.len();
        let first = &self.files[self.external[0]];
        // Don't print passwords, URL parameters or paths from the playlist.
        let address = first.to_string_lossy();
        let host = address
            .split_once("://")
            .map_or_else(|| address.trim_start_matches(['/', '\\']), |(_, s)| s)
            .split(['/', '\\', '?', '#'])
            .next()
            .unwrap_or_default();
        let host = if !host.is_empty()
            && host.len() <= 30
            && host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-:[]".contains(&c))
        {
            host
        } else {
            "Network address"
        };
        match count {
            1 => host.into(),
            _ => format!("{count} entries · first at {host}"),
        }
    }
    fn choose(&mut self, choice: Choice) {
        if choice == Choice::Local && !self.external.is_empty() {
            let mut next = self.external.iter().copied().peekable();
            let mut index = 0;
            self.files.retain(|_| {
                let local = next.next_if_eq(&index).is_none();
                index += 1;
                local
            });
        }
    }
}

impl Player {
    pub(super) fn playlist_batch(&mut self, replace: bool) -> Pending {
        // SDL delivers one drop event per file. Review the whole batch in
        // order, including items dropped while a decision is pending.
        if self.ui.menu == Some(Menu::Playlist) {
            self.ui.menu = None;
            if let Some(batch) = self.ui.pending_playlist.take()
                && !replace
                && batch.saved.is_none()
            {
                return batch;
            }
        }
        Pending::new(replace)
    }
    pub(super) fn review_playlist(&mut self, batch: Pending) {
        if batch.external.is_empty() {
            self.finish_playlist(batch, Choice::Local);
            return;
        }
        self.let_go();
        // No click on a previous request can approve this one before it is drawn.
        self.ui.buttons.clear();
        self.ui.titles.clear();
        self.ui.focus = None;
        self.ui.page = 0;
        self.ui.menu = Some(Menu::Playlist);
        self.ui.pending_playlist = Some(batch);
    }
    pub(super) fn finish_playlist(&mut self, mut batch: Pending, choice: Choice) {
        batch.choose(choice);
        if let Some(saved) = batch.saved {
            self.use_saved(saved, batch.files);
        } else {
            self.add_files(batch);
        }
    }
}

#[test]
fn playlist_network_entries_need_a_choice() {
    let path = Path::new("mix.m3u8");
    let text = "a.mp3\nhttps://example.org/song?token=private\nhttp://example.org/b\n\
                radio+http://example.org/channel\nradio+https://example.org/station\n\
                rtp://127.0.0.1:5004\nrtsp://example.org/session\nc.mp3";
    let mut batch = Pending::new(true);
    batch.extend(path, parse_playlist(path, text, true));
    assert_eq!(batch.external, [1, 2, 3, 4, 5, 6]);
    assert_eq!(batch.description(), "6 entries · first at example.org");
    batch.choose(Choice::Local);
    assert_eq!(batch.files, ["a.mp3", "c.mp3"].map(PathBuf::from));
}

#[cfg(windows)]
#[test]
fn local_playlist_requires_consent_before_accessing_a_share() {
    let mut batch = Pending::new(true);
    batch.extend(
        Path::new(r"C:\mix.m3u"),
        vec![r"\\host\share\clip.mp4".into()],
    );
    assert!(!batch.has_local());
    assert_eq!(batch.description(), "host");
    batch.choose(Choice::Local);
    assert!(batch.files.is_empty());
}

#[cfg(test)]
fn press(p: &mut Player, c: &mut WindowCanvas, font: &Font, choice: Choice) {
    view::draw(c, font, p).unwrap();
    let button =
        p.ui.buttons
            .iter()
            .find(|(_, a)| matches!(a, Action::Playlist(which) if *which == choice))
            .unwrap()
            .0;
    let selected = p.hit(button.center().x, button.center().y).unwrap();
    p.action(selected, c).unwrap();
    assert!(p.ui.pending_playlist.is_none());
}

#[cfg(test)]
pub(super) fn exercise(p: &mut Player, c: &mut WindowCanvas, font: &Font, dir: &Path) {
    let source = dir.join("mixed.pls");
    let original = p.list.clone();
    p.action(Action::Menu(Menu::Files), c).unwrap();
    view::draw(c, font, p).unwrap();
    assert!(p.ui.buttons.iter().any(|b| matches!(b.1, Action::Scan)));
    p.action(Action::Hide, c).unwrap();
    fs::write(
        &source,
        "[playlist]\nFile1=https://example.invalid/playlist.mp3\nFile2=b.y4m\n",
    )
    .unwrap();
    p.ingest(vec![source.clone()], true);
    p.drain_storage().unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Playlist));
    assert_eq!(p.list, original);
    view::draw(c, font, p).unwrap();
    assert!(p.ui.titles.is_empty());
    p.action(Action::Hide, c).unwrap();
    assert_eq!(p.list, original);
    assert!(p.ui.pending_playlist.is_none());
    exercise_consent(p, c, font, dir);
    exercise_network_only(p, c, font, source);
    exercise_snapshot(p, c, font, dir);
}

#[cfg(test)]
fn exercise_consent(p: &mut Player, c: &mut WindowCanvas, font: &Font, dir: &Path) {
    let source = dir.join("mixed.pls");
    let a = dir.join("a.y4m");
    let b = dir.join("b.y4m");
    let url = PathBuf::from("https://example.invalid/playlist.mp3");
    // Opening the same file again never substitutes for consent.
    p.ingest(vec![source.clone()], true);
    p.drain_storage().unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Playlist));
    view::draw(c, font, p).unwrap();
    p.ingest(vec![a.clone()], false);
    p.drain_storage().unwrap();
    assert!(p.ui.buttons.is_empty());
    press(p, c, font, Choice::Local);
    p.wait_ready();
    assert_eq!(p.list, [b.clone(), a.clone()]);

    // No playback or preloading occurs in this check of the approved list.
    p.ingest(vec![source.clone()], false);
    p.drain_storage().unwrap();
    fs::write(&source, "[playlist]\nFile1=https://changed.invalid/other\n").unwrap();
    press(p, c, font, Choice::Allow);
    assert_eq!(p.list, [b.clone(), a.clone(), url, b.clone()]);
    p.clear();
}

#[cfg(test)]
fn exercise_network_only(p: &mut Player, c: &mut WindowCanvas, font: &Font, source: PathBuf) {
    // An all-network playlist must wait even on an empty queue.
    p.ingest(vec![source], true);
    p.drain_storage().unwrap();
    view::draw(c, font, p).unwrap();
    assert!(p.list.is_empty() && !p.loader.busy());
    assert!(
        !p.ui
            .buttons
            .iter()
            .any(|b| matches!(b.1, Action::Playlist(Choice::Local)))
    );
    p.action(Action::Hide, c).unwrap();
    assert!(p.list.is_empty() && p.ui.pending_playlist.is_none());
}

#[cfg(test)]
fn exercise_snapshot(p: &mut Player, c: &mut WindowCanvas, font: &Font, dir: &Path) {
    let a = dir.join("a.y4m");
    let snapshot = dir.join("snapshot.m3u8");
    fs::write(&snapshot, "a.y4m\nhttps://example.invalid/playlist.mp3").unwrap();
    p.ui.lib.saved = vec![snapshot];
    p.open_saved(0).unwrap();
    p.drain_storage().unwrap();
    assert!(p.list.is_empty());
    assert_eq!(p.ui.menu, Some(Menu::Playlist));
    press(p, c, font, Choice::Local);
    p.wait_ready();
    assert_eq!(p.ui.lib.title(), "snapshot");
    assert_eq!(p.list, [a]);
}
