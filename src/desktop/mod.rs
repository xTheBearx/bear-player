use super::*;
use bear_player::system::read_text;
mod associations;
mod awake;
mod bindings;
mod captions;
mod capture;
#[allow(unsafe_code)]
mod card;
mod compare;
mod deinterlace;
mod dials;
pub mod files;
mod integration;
mod keys;
mod library;
mod look;
mod mend;
mod modal;
pub(super) mod picture;
mod playlist;
#[cfg(test)]
mod restless;
use look::Look;
mod sidecars;
mod signature;
mod updates;
mod upnp;
mod view;
pub(crate) mod zoom;
use files::{Dialog, History};
/// The picture of the program.
#[cfg(not(windows))]
const ICON: &[u8] = include_bytes!("../../packaging/icon.png");
/// The icon as red, green, blue and alpha with its width, which is also its
/// height. Pictures have no alpha here, so the round corners are cut again.
#[cfg(not(windows))]
pub fn icon() -> Option<(Vec<u8>, usize)> {
    let mut m = Media::decode(ICON)?;
    let (rgb, n) = (m.frames.pop()?, m.w);
    // As in packaging/icon.svg.
    let radius = n as f64 * 100. / 512.;
    let plain = rgb.get(3 * (n / 2)..)?.first_chunk::<3>()?;
    let inside = |v: usize| {
        let v = v as f64 + 0.5;
        (radius - v).max(v - (n as f64 - radius)).max(0.)
    };
    let mut out = Vec::with_capacity(n * n * 4);
    for (i, pixel) in rgb.chunks_exact(3).enumerate() {
        let far = inside(i % n).hypot(inside(i / n)) - radius;
        out.extend_from_slice(if far > -2. { plain } else { pixel });
        out.push(((0.5 - far).clamp(0., 1.) * 255.) as u8)
    }
    Some((out, n))
}
#[cfg(not(windows))]
#[test]
fn program_has_icon() {
    let (rgba, n) = icon().unwrap();
    assert_eq!((n, rgba.len()), (256, 256 * 256 * 4));
    let at = |x: usize, y: usize| &rgba[4 * (y * 256 + x)..][..4];
    // A white ring on orange, with round corners.
    for (x, y) in [(0, 0), (255, 0), (0, 255), (255, 255)] {
        assert_eq!(at(x, y)[3], 0)
    }
    for (x, y) in [(128, 0), (128, 128), (20, 20)] {
        assert_eq!(at(x, y), [232, 115, 12, 255])
    }
    assert_eq!(at(128, 60), [255; 4])
}
const COLORS: [Color; 6] = [
    GOLD,
    Color::RGB(99, 219, 196),
    Color::RGB(128, 190, 255),
    Color::RGB(207, 165, 255),
    Color::RGB(255, 150, 160),
    Color::RGB(180, 223, 113),
];
#[derive(Default, PartialEq, Eq, Clone, Copy)]
pub enum Layout {
    #[default]
    Split,
    Cinema,
    Compact,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Menu {
    Main,
    Disc,
    Servers,
    Network,
    Playlist,
    Files,
    Library,
    Continue,
    Search,
    Name,
    Bookmark,
    Saved,
    Marks,
    Tabs,
    AddTo,
    Recent,
    Audio,
    Sound,
    Devices,
    Subtitles,
    Style,
    Secondary,
    Find,
    Align,
    Video,
    Chapters,
    Color,
    Size,
    View,
    Play,
    Defaults,
    Updates,
}
/// A file dialog, and what it is about. Playback goes on meanwhile and may
/// have come to another file when it is answered.
struct Asking {
    dialog: Dialog,
    answer: std::sync::mpsc::Receiver<Result<Vec<PathBuf>, String>>,
    list: Vec<PathBuf>,
    file: Option<PathBuf>,
}
/// How the player got over damage that stopped the decoder.
#[derive(Default)]
pub struct Rescue {
    pub opening: bool,
    pub tries: u32,
    /// Where it began, and where the file was opened again.
    pub from: f64,
    pub place: f64,
}
#[derive(Clone, Copy)]
enum Action {
    /// Leaves the menu as it is. In a menu, a heading or a line.
    Keep,
    Slide(dials::Dial),
    /// The line of the equalizer.
    Line,
    Beside(dials::Side),
    DiscButton(usize),
    Browse(Option<usize>),
    Back,
    Connect(bool),
    Playlist(playlist::Choice),
    Scan,
    Buffer,
    Adjust(picture::Adjustment),
    Key(K),
    Tab(Option<usize>),
    CloseTab(usize),
    /// Take a file out of the queue.
    Drop(usize),
    /// Enter an address to add to the queue.
    AddAddress,
    Sort(usize),
    Filter(usize),
    Watch,
    Name(bool),
    Store(bool),
    Saved(usize),
    Mark(usize),
    View(Layout),
    Menu(Menu),
    Dialog(Dialog),
    Recent(usize),
    Audio(usize),
    Sound(dsp::Control),
    Device(Option<usize>),
    Channels(u8),
    Chapter(usize),
    Subtitle(usize),
    Second(Option<usize>),
    Style(captions::Setting),
    Jump(usize),
    Sync(usize),
    Accent(Option<usize>),
    Size(Option<usize>),
    SelectLook(Look),
    Details,
    Copy,
    Reload,
    /// Write a playable copy of the damaged file.
    Repair,
    Remember(bool),
    Card,
    Decode,
    SkipMissing,
    Group(usize),
    FileType(usize),
    ApplyDefaults,
    CheckUpdate,
    InstallUpdate,
    ResetSelection,
    ToggleQueue,
    Hide,
    Remove,
    Track(usize),
    Seek,
    /// Seconds forward, or back.
    Skip(i32),
    Volume,
    Clear,
    Forget,
}
#[derive(Default)]
pub struct Desktop {
    defaults: associations::Picker,
    updates: updates::Updates,
    disc: Vec<bear_player::dvd::Destination>,
    disc_revision: u64,
    navigation: bear_player::dvd::Navigation,
    disc_picture: Option<bear_player::dvd::MenuPicture>,
    servers: upnp::Browser,
    url: String,
    buffer: usize,
    pub(super) generation: u64,
    pub(super) inspector: usize,
    pub(super) compare: compare::Compare,
    bindings: bindings::Bindings,
    watch: library::Watch,
    lib: library::Library,
    pending_playlist: Option<playlist::Pending>,
    bitmaps: std::collections::HashMap<String, Vec<bear_player::bitmap::Bitmap>>,
    sidecars: sidecars::Sidecars,
    sub: captions::Captions,
    capture: capture::Capture,
    pub(super) adaptive: deinterlace::Adaptive,
    pub(super) behind: bool,
    pub(super) picture: picture::Picture,
    /// The colours that the graphics card can convert.
    pub(super) card: bear_player::Card,
    pip: Option<((u32, u32), (i32, i32), bool)>,
    pub history: History,
    pub captions: Vec<(String, Vec<Cue>)>,
    pub caption: usize,
    pub audio_index: usize,
    output_devices: Vec<String>,
    pub repeat_all: bool,
    pub shuffle: bool,
    bag: Vec<usize>,
    past: Vec<usize>,
    layout: Layout,
    collapsed: bool,
    offset: usize,
    drag: Option<usize>,
    hover: Option<usize>,
    menu: Option<Menu>,
    page: usize,
    buttons: Vec<(Rect, Action)>,
    /// The menu bar as last drawn.
    titles: Vec<(Rect, Menu)>,
    mouse: (i32, i32),
    /// Where the picture is, what stands on it, and whether it was pressed.
    film: Option<Rect>,
    covers: Vec<Rect>,
    pressed: bool,
    pub scrub: bool,
    /// Left end and width of the volume control while it is held.
    dial: Option<(i32, i32)>,
    /// The volume as last seen, and when it was changed.
    volume: Option<f32>,
    loud: Option<Instant>,
    /// The side panel shows what the file is.
    facts: bool,
    scroll: usize,
    /// The window fills the screen and the controls float over the picture.
    full: bool,
    /// Panel over the full screen picture: details, or else the queue.
    over: Option<bool>,
    /// Left end, width and top of the seek bar as last drawn.
    track: (i32, i32, i32),
    mend: mend::Mend,
    fit: zoom::Fit,
    /// Size and time of a file with missing parts when it was opened.
    stamp: Option<(u64, Option<std::time::SystemTime>)>,
    tried: Option<(f64, Instant)>,
    hidden: bool,
    held: Option<dials::Held>,
    /// The slider that the keys move.
    focus: Option<dials::Dial>,
    /// The menu has to show that slider.
    reveal: bool,
    /// The last band that was moved.
    band: Option<usize>,
    /// The menu is longer than its place.
    long: bool,
    /// Switches for the view, the bands and the dynamics.
    pills: [dials::Pill; 3],
    beside: dials::Beside,
    pub rescue: Rescue,
    /// The file dialog that is open.
    asking: Option<Asking>,
    /// The address goes to the end of the queue.
    append: bool,
    /// When the levels last fell, and those that stand in the text.
    heard: Option<Instant>,
    told: Option<(Instant, [f32; 31])>,
}
impl Player {
    /// The details of the file, and what decodes its video.
    fn facts(&self) -> Option<bear_player::Details> {
        let mut d = self.loader.details()?.clone();
        let m = self.media.as_ref().filter(|m| m.video);
        if self.ui.history.decode
            && let Some(m) = m
            && let Some(s) = d.sections.iter_mut().find(|s| s.title == "Video")
        {
            let device = m.device().unwrap_or("Processor".into());
            // Before the long rows about the encoder.
            let names = ["Codec", "Profile"];
            let at = s.rows.iter().rposition(|r| names.contains(&r.0.as_str()));
            s.rows
                .insert(at.map_or(0, |i| i + 1), ("Decoded by".into(), device))
        }
        Some(d)
    }
    pub(super) fn clear_preview(&mut self) {
        self.ui.sidecars.cancel();
        self.ui.capture.clear_preview();
        self.ui.bitmaps.clear();
    }
    fn reset_order(&mut self) {
        self.ui.past.clear();
        self.ui.bag.clear();
        if !self.ui.shuffle {
            return;
        }
        let mut seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as usize
            | 1;
        let bag = &mut self.ui.bag;
        bag.extend((0..self.list.len()).filter(|i| *i != self.idx));
        for i in (1..bag.len()).rev() {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            bag.swap(i, seed % (i + 1))
        }
    }
    pub fn advance(&mut self, manual: bool) {
        if self.list.is_empty() {
            return;
        }
        // The end of an incomplete file may have arrived by now.
        let reloading = self.loader.busy() && self.ui.tried.is_some_and(|t| t.0 == self.pos);
        if !manual && (reloading || self.grown()) {
            return;
        }
        if !manual
            && let Some(path) = self.list.get(self.idx)
            && let Some((target, t)) = self.ui.navigation.finish(path)
        {
            if target == *path {
                self.seek(t);
            } else {
                self.open_destination(target, t);
            }
            return;
        }
        let next = if self.ui.shuffle {
            if self.ui.bag.is_empty() && (manual || self.ui.repeat_all) {
                self.reset_order()
            }
            let n = self
                .ui
                .bag
                .pop()
                .or_else(|| (manual || self.ui.repeat_all).then_some(self.idx));
            if n.is_some() {
                self.ui.past.push(self.idx)
            }
            n
        } else if self.idx + 1 < self.list.len() {
            Some(self.idx + 1)
        } else if self.ui.repeat_all || manual {
            Some(0)
        } else {
            None
        };
        if let Some(i) = next {
            self.start(i, false)
        } else {
            self.stop();
            self.remember()
        }
    }
    pub fn previous(&mut self) {
        if self.ui.shuffle {
            if let Some(i) = self.ui.past.pop() {
                self.ui.bag.push(self.idx);
                self.start(i, false)
            }
        } else {
            self.start(self.idx.saturating_sub(1), false)
        }
    }
    /// Store the position now and then. This is no time to wait for a disk.
    fn checkpoint(&mut self) {
        self.note();
        if let Err(e) = self.ui.history.write_soon() {
            self.msg = format!("History error · {e}")
        }
    }
    pub fn remember(&mut self) {
        self.note();
        if let Err(e) = self.ui.history.write() {
            self.msg = format!("History error · {e}")
        }
    }
    fn note(&mut self) {
        if self.ui.history.file.is_some()
            && self.media.is_some()
            && let Some(path) = self.list.get(self.idx)
        {
            if !bear_player::network::remote(path) {
                self.ui.history.record(path, self.pos)
            }
        }
    }
    // Snapshot names outside painting. A click must select the device as
    // displayed even when a hotplug notification precedes it in the batch.
    fn refresh_devices(&mut self) {
        self.ui.output_devices.clear();
        if let Some(system) = self.audio.system() {
            for i in 0..system.num_audio_playback_devices().unwrap_or(0) {
                if let Ok(name) = system.audio_playback_device_name(i) {
                    self.ui.output_devices.push(name)
                }
            }
        }
    }
    pub(super) fn discard_mark(&mut self) {
        self.ui.lib.pending = None;
    }
    pub(super) fn enter_disc(&mut self) {
        let mut visited = Vec::new();
        loop {
            visited.push(self.idx);
            let Some((target, time)) = self.ui.navigation.enter(&self.list[self.idx]) else {
                break;
            };
            let next = self.queue_destination(target);
            if next == self.idx {
                self.ui.lib.pending = Some(time);
                break;
            }
            if visited.len() >= 16 || visited.contains(&next) {
                break;
            }
            self.idx = next;
            self.ui.lib.pending = Some(time);
            if time > 0. {
                break;
            }
        }
    }
    fn queue_destination(&mut self, path: PathBuf) -> usize {
        self.list
            .iter()
            .position(|v| v == &path)
            .unwrap_or_else(|| {
                self.list.push(path);
                self.list.len() - 1
            })
    }
    fn open_destination(&mut self, path: PathBuf, t: f64) {
        let i = self.queue_destination(path);
        self.start(i, false);
        if self.idx == i && t > 0. {
            self.ui.lib.pending = Some(t);
        }
        self.reset_order()
    }
    pub fn load(&mut self, i: usize) {
        self.start(i, true);
        self.reset_order()
    }
    pub fn tracks(&mut self, restore: bool) {
        let path = self.list[self.idx].clone();
        let abs = files::saved_path(&path).unwrap_or(path);
        let t = self
            .ui
            .history
            .recent
            .iter()
            .find(|x| x.0 == abs)
            .map_or(0., |x| x.1);
        self.ui.audio_index = 0;
        self.ui.caption = 0;
        self.ui.sub.reset();
        self.delay = 0.;
        if let Some(m) = self.media.as_mut() {
            self.ui.sub.fonts = std::mem::take(&mut m.fonts);
        }
        self.ui.captions.clear();
        if let Some(m) = &self.media {
            let duration = m.duration();
            self.ui.captions = embedded(m);
            // An explicit tab, bookmark or disc position takes priority
            // over history. Seek just once, before saving the new position.
            if let Some(target) = self.ui.lib.pending.take() {
                self.seek(target)
            } else if restore && t > 0. && t < duration {
                self.seek(t)
            }
        }
        self.discover_captions(abs);
        self.remember()
    }
    /// More may be known of a file that began to play before it was read.
    pub fn learn(&mut self) {
        let Some(m) = &mut self.media else { return };
        let facts = m.learn();
        if !std::mem::take(&mut m.fresh) {
            return;
        }
        let mut fonts = std::mem::take(&mut m.fonts);
        fonts.append(&mut self.ui.sub.fonts);
        self.ui.sub.fonts = fonts;
        // Captions of other files follow those of the film.
        let new = embedded(m);
        let old = self.ui.captions.len().min(new.len());
        let i = self.ui.caption;
        if i < old && self.ui.captions[i].1 == self.cues {
            self.cues = new[i].1.clone()
        }
        self.ui.captions.splice(..old, new);
        if let Some(facts) = facts {
            self.loader.learn(facts.details);
            if let Some(m) = self.media.take() {
                self.watch_growth(&m);
                self.media = Some(m)
            }
        }
    }
    fn reorder(&mut self, i: usize, j: usize) {
        if i == j || i >= self.list.len() || j >= self.list.len() {
            return;
        }
        let old = self.list.remove(i);
        self.list.insert(j, old);
        self.idx = if i == self.idx {
            j
        } else if i < self.idx && self.idx <= j {
            self.idx - 1
        } else if j <= self.idx && self.idx < i {
            self.idx + 1
        } else {
            self.idx
        };
        self.reset_order()
    }
    fn clear(&mut self) {
        self.ui.watch = Default::default();
        self.ui.compare.close();
        self.remember();
        self.stop();
        self.loader.clear_details();
        self.media = None;
        self.idx = 0;
        self.list.clear();
        self.clear_preview();
        self.cues.clear();
        self.ui.captions.clear();
        self.ui.offset = 0;
        self.reset_order()
    }
    fn ingest(&mut self, paths: Vec<PathBuf>, replace: bool) {
        let mut batch = self.playlist_batch(replace);
        for path in paths {
            if bear_player::network::remote(&path) {
                batch.files.push(path)
            } else if matches!(
                extension(&path).as_str(),
                "srt" | "vtt" | "ass" | "ssa" | "sub" | "idx" | "sup"
            ) {
                batch.captions.push(path)
            } else if let Some(titles) = disc_entries(&path) {
                batch.files.extend(titles)
            } else if path.is_dir() {
                match files::folder(&path) {
                    Ok(v) => batch.files.extend(v),
                    Err(e) => self.msg = e,
                }
            } else {
                match extension(&path).as_str() {
                    "pls" | "m3u" | "m3u8" => match read_text(&path, 16 << 20) {
                        Ok(s) => batch.extend(&path, parse_playlist(&path, &s, true)),
                        Err(e) => self.msg = e,
                    },
                    _ => batch.files.push(path),
                }
            }
        }
        self.review_playlist(batch)
    }
    fn add_files(&mut self, songs: Vec<PathBuf>, subs: Vec<PathBuf>, replace: bool) {
        if !songs.is_empty() {
            if replace {
                self.ui.lib.filter = 0;
                self.ui.lib.query.clear();
                self.clear()
            }
            let empty = self.list.is_empty();
            self.list.extend(songs);
            if empty {
                self.load(0)
            } else {
                self.reset_order()
            }
        } else if subs.is_empty() {
            self.msg = "No playable entries found".into()
        }
        for p in subs {
            self.open_caption(p);
        }
    }
    fn dialog(&mut self, d: Dialog) {
        if self.list.is_empty() && matches!(d, Dialog::Save | Dialog::Healthy) {
            self.msg = match d {
                Dialog::Save => "Nothing to save",
                _ => "Open the damaged file first",
            }
            .into();
            return;
        }
        if self.ui.asking.is_some() {
            self.msg = "A file dialog is still open, perhaps behind another window".into();
            return;
        }
        // The film goes on, and the window answers, while the dialog is open.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(files::choose(d)));
        self.ui.asking = Some(Asking {
            dialog: d,
            answer: rx,
            list: self.list.clone(),
            file: self.list.get(self.idx).cloned(),
        })
    }
    /// Take what was chosen in the file dialog.
    fn answer(&mut self) {
        let Some(asking) = &self.ui.asking else {
            return;
        };
        let chosen = match asking.answer.try_recv() {
            Ok(v) => v,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("The file dialog failed".into()),
        };
        let Some(Asking {
            dialog: d,
            list,
            file,
            ..
        }) = self.ui.asking.take()
        else {
            return;
        };
        match chosen {
            Ok(v) if v.is_empty() => (),
            Ok(v) if d == Dialog::Save => {
                self.msg = files::save(&v[0], &list)
                    .err()
                    .unwrap_or_else(|| "Playlist saved".into())
            }
            Ok(mut v) if d == Dialog::Healthy => self.mend_file(file, Some(v.remove(0))),
            Ok(mut v) if d == Dialog::Compare => {
                self.msg = if self.media.as_ref().is_some_and(|m| m.video) {
                    self.ui.compare.open(v.remove(0));
                    "Opening comparison…"
                } else {
                    "Play a video before comparing"
                }
                .into()
            }
            Ok(v) => self.ingest(
                v,
                !matches!(d, Dialog::Add | Dialog::AddFolder | Dialog::Subtitle),
            ),
            Err(e) => self.msg = e,
        }
    }
    // Media keys are independent of text entry. Consume repeats without
    // toggling twice or skipping through the playlist while a key is held.
    fn media_key(&mut self, event: &Event, c: &mut WindowCanvas) -> Result<bool, String> {
        let Event::KeyDown {
            keycode: Some(key),
            keymod,
            repeat,
            ..
        } = *event
        else {
            return Ok(false);
        };
        let transport = match key {
            K::AudioPlay => K::Space,
            K::AudioPrev => K::P,
            K::AudioNext => K::N,
            K::AudioStop => K::S,
            _ => return Ok(false),
        };
        if !repeat {
            let ctrl =
                keymod.intersects(sdl2::keyboard::Mod::LCTRLMOD | sdl2::keyboard::Mod::RCTRLMOD);
            if let Some(action) = self.ui.bindings.lookup(key, ctrl) {
                self.action(action, c)?;
            } else {
                self.key(transport);
            }
        }
        Ok(true)
    }
    fn action(&mut self, a: Action, c: &mut WindowCanvas) -> Result<(), String> {
        // Ignore an old button hit after a shortcut or drop has changed menus.
        if matches!(a, Action::Scan) && self.ui.menu != Some(Menu::Files) {
            return Ok(());
        }
        if matches!(a, Action::Decode) && crate::engine::isolated::enabled() {
            self.msg = view::DECODE_UNAVAILABLE.into();
            return Ok(());
        }
        let page = self.ui.page;
        let old = self.ui.menu.take();
        self.ui.page = 0;
        if old == Some(Menu::Playlist) && !matches!(a, Action::Keep | Action::Playlist(_)) {
            self.ui.pending_playlist = None;
        }
        match a {
            Action::Playlist(choice) if old == Some(Menu::Playlist) => {
                if let Some(batch) = self.ui.pending_playlist.take() {
                    self.finish_playlist(batch, choice);
                }
            }
            Action::Scan => {
                let enabled = !crate::antivirus::enabled();
                crate::antivirus::set(enabled);
                // The next track may already have been buffered under the
                // previous setting. Reopen it under the new scan policy.
                self.next.cancel();
                self.ui.capture.clear_preview();
                if let Some(path) = self.list.get(self.idx) {
                    self.loader.reopen_pending(path);
                }
                self.msg = if enabled {
                    "Scan before playback is on for this session"
                } else {
                    "Scan before playback is off for this session"
                }
                .into();
                self.ui.page = page;
                self.ui.menu = old
            }
            Action::Keep | Action::Slide(_) | Action::Line | Action::Beside(_) => {
                if let Action::Beside(side) = a {
                    self.ui.beside.open = Some(side)
                }
                self.ui.menu = old;
                self.ui.page = page
            }
            Action::Tab(i) => self.switch_tab(i),
            Action::CloseTab(i) => self.close_tab(i),
            Action::Drop(i) if i == self.idx => self.action(Action::Remove, c)?,
            Action::Drop(i) if i < self.list.len() => self.drop_file(i),
            Action::AddAddress => {
                self.ui.append = true;
                self.ui.menu = Some(Menu::Network)
            }
            Action::Sort(kind) => self.sort_list(kind),
            Action::Watch => self.toggle_watch(),
            Action::Filter(kind) => {
                self.ui.lib.filter = kind;
                self.ui.offset = 0
            }
            Action::Name(smart) => {
                self.ui.lib.smart = smart;
                self.ui.lib.input.clear();
                self.ui.menu = Some(Menu::Name);
            }
            Action::Store(bookmark) => {
                self.msg = match self.save_named(bookmark) {
                    Ok(()) => "Saved".into(),
                    Err(e) => e,
                };
            }
            Action::Saved(i) => {
                if let Err(e) = self.open_saved(i) {
                    self.msg = e
                }
            }
            Action::Mark(i) => {
                if let Some((_, path, t)) = self.ui.lib.marks.get(i).cloned() {
                    self.ingest(vec![path], true);
                    self.ui.lib.pending = Some(t);
                }
            }
            Action::Browse(i) => {
                if let Some(url) = self.ui.servers.open(i) {
                    self.ingest(vec![url.into()], true)
                } else {
                    self.ui.menu = Some(Menu::Servers)
                }
            }
            Action::Back => {
                self.ui.servers.up();
                self.ui.menu = Some(Menu::Servers)
            }
            Action::Connect(radio) => {
                let replace = !self.ui.append;
                let url = std::mem::take(&mut self.ui.url);
                let url = url.trim();
                if url.starts_with("rtp://") || url.starts_with("rtsp://") {
                    self.ingest(vec![url.into()], replace)
                } else if url.starts_with("http://") || url.starts_with("https://") {
                    self.ingest(
                        vec![PathBuf::from(if radio {
                            format!("radio+{url}")
                        } else {
                            url.to_owned()
                        })],
                        replace,
                    )
                } else {
                    self.msg = "Enter HTTP, HTTPS, RTP or RTSP".into()
                }
            }
            Action::Buffer => {
                self.ui.buffer = (self.ui.buffer + 1) % 4;
                bear_player::network::set_buffer([256, 1024, 4096, 64][self.ui.buffer]);
                self.ui.menu = Some(Menu::Network);
            }
            Action::DiscButton(i) => {
                if let Some((_, path, t)) = self.ui.disc.get(i).cloned() {
                    self.ui.navigation.activate(i);
                    self.open_destination(path, t);
                }
            }
            Action::Menu(m) => {
                if m == Menu::Devices && old != Some(m) {
                    self.refresh_devices();
                }
                if m == Menu::Defaults {
                    self.ui.defaults.selected.clear();
                    self.ui.defaults.group = 0;
                }
                if m == Menu::Disc {
                    self.ui.disc_revision = self.ui.disc_revision.wrapping_add(1);
                    (self.ui.disc, self.ui.disc_picture) = self
                        .list
                        .get(self.idx)
                        .map(|p| self.ui.navigation.presentation(p, self.pos))
                        .unwrap_or_default();
                }
                if matches!(m, Menu::Library | Menu::Marks | Menu::Saved) {
                    self.discover()
                }
                if m == Menu::Bookmark {
                    self.ui.lib.input.clear();
                }
                self.ui.append = false;
                if m == Menu::Search {
                    self.ui.offset = 0;
                    self.ui.facts = false;
                    if self.ui.full {
                        self.ui.over = Some(false)
                    } else {
                        self.ui.collapsed = false
                    }
                }

                if old != Some(m) {
                    self.ui.menu = Some(m)
                }
            }
            Action::Sound(control) => {
                self.retune(control);
                self.ui.menu = Some(Menu::Sound);
                self.ui.page = page;
            }
            Action::Channels(n) => {
                self.output(self.device.clone(), n);
                self.ui.history.channels = self.audio.wanted();
                self.store()
            }
            Action::Device(None) => self.output(None, self.audio.wanted()),
            Action::Device(Some(i)) => {
                if let Some(name) = self.ui.output_devices.get(i) {
                    self.output(Some(name.clone()), self.audio.wanted())
                } else {
                    self.msg = "No sound device found".into()
                }
            }
            Action::Adjust(a) => {
                self.repaint(a);
                self.ui.page = page;
                self.ui.menu = Some(Menu::Video);
            }
            Action::Key(K::Z) => {
                self.fade = match self.fade {
                    0 => 1,
                    1 => 3,
                    3 => 5,
                    _ => 0,
                };
                self.seek(self.pos);
                self.msg = format!("Audio crossfade · {} s", self.fade);
            }
            Action::Key(K::I) => {
                self.loader.interval = (self.loader.interval + 1) % 7;
                if self.media.as_ref().is_some_and(|m| m.still) {
                    let paused = !self.playing;
                    self.start(self.idx, false);
                    self.playing = !paused;
                }
                self.msg = format!("Slideshow · {} s per image", self.loader.seconds());
            }
            Action::Key(K::F10) => {
                self.ui.inspector = (self.ui.inspector + 1) % 4;
            }
            Action::Key(K::F7) => {
                if self.ui.compare.active() {
                    self.ui.compare.close();
                    self.msg = "Comparison closed".into()
                } else if self.media.as_ref().is_some_and(|m| m.video) {
                    self.dialog(Dialog::Compare)
                } else {
                    self.msg = "Play a video before comparing".into()
                }
            }
            Action::Key(K::F8) => self.export(false),
            Action::Key(K::F9) => self.export(true),
            Action::Key(K::Y) => {
                use sdl2::video::WindowPos::Positioned;
                let window = c.window_mut();
                if let Some(((w, h), (x, y), pin)) = self.ui.pip.take() {
                    self.ui.fit.update(c, self.ui.history.size, false);
                    let window = c.window_mut();
                    window.set_size(w, h).map_err(|e| e.to_string())?;
                    window.set_position(Positioned(x), Positioned(y));
                    window.set_always_on_top(pin);
                } else {
                    window.set_fullscreen(FullscreenType::Off)?;
                    self.ui.pip =
                        Some((window.size(), window.position(), window.is_always_on_top()));
                    self.ui.fit.update(c, self.ui.history.size, true);
                    let window = c.window_mut();
                    let (w, h) = zoom::mini();
                    window.set_size(w, h).map_err(|e| e.to_string())?;
                    window.set_always_on_top(true);
                }
                self.ui.hidden = self.ui.pip.is_some();
            }
            Action::Key(K::U) => {
                let pin = !c.window().is_always_on_top();
                c.window_mut().set_always_on_top(pin);
            }
            Action::Dialog(d) => self.dialog(d),
            Action::Recent(i) => {
                if let Some((p, _)) = self.ui.history.recent.get(i) {
                    self.ingest(vec![p.clone()], true)
                }
            }
            Action::View(v) => {
                self.ui.layout = v;
                self.ui.facts &= v != Layout::Cinema;
                self.ui.collapsed = v == Layout::Cinema
            }
            Action::ToggleQueue | Action::Details if self.ui.full => {
                let facts = matches!(a, Action::Details);
                self.ui.over = Some(facts).filter(|_| self.ui.over != Some(facts));
                self.ui.scroll = 0
            }
            Action::ToggleQueue => {
                // From the details the first press goes back to the queue.
                self.ui.collapsed = !self.ui.collapsed && !self.ui.facts;
                self.ui.facts = false
            }
            Action::Chapter(i) => {
                if let Some((t, _)) = self.media.as_ref().and_then(|m| m.chapters.get(i)) {
                    self.seek(*t)
                }
            }
            Action::Audio(i) => {
                if let Some(p) = self.list.get(self.idx) {
                    self.loader.open(p.clone(), i, false);
                }
            }
            Action::Style(setting) => {
                if matches!(setting, captions::Setting::Reset) {
                    self.delay = 0.;
                }
                self.ui.sub.adjust(setting);
                self.ui.menu = Some(Menu::Style);
            }
            Action::Second(n) => {
                self.keep_caption();
                self.ui.sub.second = n;
                self.cc = true;
            }
            Action::Jump(i) => {
                if let Some((a, _, _)) = self.cues.get(i) {
                    self.seek(a * self.ui.sub.rate() + self.delay);
                }
            }
            Action::Sync(i) => {
                if let Some((a, _, _)) = self.cues.get(i) {
                    self.msg = self.ui.sub.align(*a, self.pos, &mut self.delay);
                }
            }
            Action::Key(K::F5 | K::F6) => {
                let t = (self.pos - self.delay) / self.ui.sub.rate();
                let index = if matches!(a, Action::Key(K::F5)) {
                    self.cues
                        .partition_point(|c| c.0 < t - 0.1)
                        .saturating_sub(1)
                } else {
                    self.cues.partition_point(|c| c.0 <= t + 0.001)
                };
                if let Some(cue) = self.cues.get(index) {
                    self.seek(cue.0 * self.ui.sub.rate() + self.delay);
                }
            }
            Action::Subtitle(i) => {
                if let Some((_, v)) = self.ui.captions.get(i) {
                    self.cc = true;
                    self.ui.caption = i;
                    self.cues = v.clone();
                    self.keep_caption();
                }
            }
            Action::Group(group) if old == Some(Menu::Defaults) => {
                self.ui.defaults.group = group;
                self.ui.menu = old;
            }
            Action::FileType(i) if old == Some(Menu::Defaults) => {
                let selected = &mut self.ui.defaults.selected;
                if !selected.insert(i) {
                    selected.remove(&i);
                }
                self.ui.menu = old;
            }
            Action::ResetSelection if old == Some(Menu::Defaults) => {
                self.ui.defaults.selected.clear();
                self.ui.menu = old;
            }
            Action::ApplyDefaults if old == Some(Menu::Defaults) => {
                self.msg = self.ui.defaults.apply();
            }
            Action::CheckUpdate => {
                self.ui.updates.check();
                self.ui.menu = Some(Menu::Updates);
            }
            Action::InstallUpdate if old == Some(Menu::Updates) => {
                self.ui.updates.install();
                self.ui.menu = old;
            }
            Action::SelectLook(look) => {
                self.ui.history.look = look;
                self.store()
            }
            Action::Accent(i) => {
                self.ui.history.accent = i;
                self.store()
            }
            Action::Size(v) => {
                self.ui.history.size = v;
                self.ui.menu = Some(Menu::Size);
                self.store()
            }
            Action::SkipMissing => {
                self.ui.history.skip = !self.ui.history.skip;
                self.store()
            }
            Action::Card => {
                self.ui.history.card = !self.ui.history.card;
                self.ui.picture.reset_frame();
                self.ui.generation = self.ui.generation.wrapping_add(1);
                self.ui.page = page;
                self.ui.menu = Some(Menu::Video);
                self.store()
            }
            Action::Decode => {
                self.ui.history.decode = !self.ui.history.decode;
                self.ui.menu = Some(Menu::Video);
                self.ui.page = page;
                if let Some(m) = &mut self.media {
                    m.decode_on_card(self.ui.history.decode)
                }
                if self.media.as_ref().is_some_and(|m| m.video && !m.live) {
                    // What is there was still decoded the other way.
                    self.seek(self.pos)
                }
                self.store()
            }
            Action::Remember(on) => {
                if let Err(e) = self.ui.history.remember(on) {
                    self.msg = format!("Settings error · {e}")
                } else if on {
                    self.remember()
                }
                self.ui.menu = Some(Menu::Recent)
            }
            Action::Details => {
                self.ui.facts = !self.ui.facts;
                self.ui.scroll = 0
            }
            Action::Copy => {
                if let Some(d) = self.facts() {
                    let clipboard = c.window().subsystem().clipboard();
                    self.msg = match clipboard.set_clipboard_text(&d.text()) {
                        Ok(()) => "Details copied".into(),
                        Err(e) => e,
                    }
                }
            }
            Action::Reload => self.reload(),
            Action::Repair => self.mend(None),
            Action::Clear => self.clear(),
            Action::Forget => {
                if let Err(e) = self.ui.history.forget() {
                    self.msg = e.to_string()
                }
            }
            Action::Remove if !self.list.is_empty() => {
                self.remember();
                let paused = !self.playing;
                self.media = None;
                self.list.remove(self.idx);
                if self.list.is_empty() {
                    self.clear()
                } else {
                    self.load(self.idx.min(self.list.len() - 1));
                    self.playing &= !paused
                }
            }
            Action::Key(K::F) => {
                let full = c.window().fullscreen_state() == FullscreenType::Off;
                c.window_mut().set_fullscreen(if full {
                    FullscreenType::Desktop
                } else {
                    FullscreenType::Off
                })?
            }
            Action::Key(K::X) => {
                self.ui.shuffle = !self.ui.shuffle;
                self.reset_order()
            }
            Action::Skip(seconds) => self.seek(self.pos + seconds as f64),
            Action::Key(k) => self.key(k),
            Action::Track(i) => self.load(i),
            _ => (),
        }
        // The sound can be paused or moved while it is compared.
        if old == Some(Menu::Sound) && matches!(a, Action::Key(_) | Action::Skip(_)) {
            self.ui.menu = old
        }
        if self.ui.menu != old {
            self.ui.focus = None
        }
        Ok(())
    }
    /// The title of the menu bar at this place.
    fn title(&self, x: i32, y: i32) -> Option<Menu> {
        let mut all = self.ui.titles.iter();
        all.find(|(r, _)| r.contains_point((x, y))).map(|t| t.1)
    }
    /// The menu that opens because the mouse came to its title while another
    /// one was open. Text that is being typed, the equalizer and the choice of
    /// file types stay until they are closed.
    fn next_title(&self, x: i32, y: i32) -> Option<Menu> {
        let open = self.ui.menu?;
        let home = view::home(open);
        let stays = matches!(
            open,
            Menu::Network
                | Menu::Playlist
                | Menu::Find
                | Menu::Align
                | Menu::Sound
                | Menu::Defaults
        );
        if stays || !view::TITLES.iter().any(|t| t.0 == home) {
            return None;
        }
        self.title(x, y).filter(|m| *m != home)
    }
    /// Nothing is held any longer. Another program may get to know that the
    /// button was let go, and the player would wait for that for ever.
    fn let_go(&mut self) {
        self.ui.dial = None;
        self.release();
        self.ui.scrub = false;
        self.ui.drag = None;
        self.ui.hover = None
    }
    fn hit(&self, x: i32, y: i32) -> Option<Action> {
        // An open menu covers the window, but not the other titles.
        if let Some(menu) = self.title(x, y) {
            return Some(Action::Menu(menu));
        }
        self.ui
            .buttons
            .iter()
            .rev()
            .find(|(r, _)| r.contains_point((x, y)))
            .map(|t| t.1)
    }
    fn slide(&mut self, x: i32) {
        if let Some((left, width)) = self.ui.dial {
            let volume = (x - left) as f32 / width as f32 * LOUDEST;
            // The mark at 100 % is easy to meet.
            self.volume = if (volume - 1.).abs() < 0.04 {
                1.
            } else {
                volume.clamp(0., LOUDEST)
            }
        }
    }
    /// Show the volume for a while whenever it changes, by whatever means.
    fn watch_volume(&mut self, asked: bool) {
        let old = self.ui.volume.replace(self.volume);
        if asked || old.is_some_and(|v| v != self.volume) {
            self.ui.loud = Some(Instant::now())
        }
    }
    /// Open the current file again, for example after more of it has arrived.
    fn reload(&mut self) {
        if let Some(p) = self.list.get(self.idx).cloned() {
            if self.media.is_none() {
                self.start(self.idx, false);
                return;
            }
            self.loader.open(p, self.ui.audio_index, false)
        }
    }
    pub(super) fn watch_growth(&mut self, m: &Playback) {
        let partial = !m.missing.is_empty() || m.notice.is_some();
        self.ui.stamp = self.current_stamp().filter(|_| partial)
    }
    fn current_stamp(&self) -> Option<(u64, Option<std::time::SystemTime>)> {
        let path = self.list.get(self.idx)?;
        if bear_player::network::remote(path) {
            return None;
        }
        let meta = path.metadata().ok()?;
        Some((meta.len(), meta.modified().ok()))
    }
    /// Open an incomplete file again if it has changed since.
    pub(super) fn grown(&mut self) -> bool {
        // While a download runs, one look at each place is enough for a while.
        let wait = Duration::from_secs(5);
        let recent = |(t, at): (f64, Instant)| (t - self.pos).abs() < 1. && at.elapsed() < wait;
        let changed = !self.ui.tried.is_some_and(recent)
            && self.ui.stamp.is_some()
            && self.current_stamp() != self.ui.stamp;
        if changed {
            self.ui.tried = Some((self.pos, Instant::now()));
            self.ui.stamp = None;
            self.reload()
        }
        changed
    }
    fn store(&mut self) {
        if let Err(e) = self.ui.history.save() {
            self.msg = format!("Settings error · {e}")
        }
    }
    fn scrub(&mut self, x: i32) {
        let (left, width, _) = self.ui.track;
        if let Some(m) = &self.media {
            self.seek((x - left) as f64 / width.max(1) as f64 * m.duration())
        }
    }
}
/// The captions that a film brings itself, with their names.
fn embedded(m: &Playback) -> Vec<(String, Vec<Cue>)> {
    let name = |i: usize| m.languages.get(i).map_or("", String::as_str);
    let tracks = m.subtitle_tracks().iter().enumerate();
    tracks
        .map(|(i, cues)| (format!("Embedded {} {}", i + 1, name(i)), cues.clone()))
        .collect()
}
fn disc_entries(path: &std::path::Path) -> Option<Vec<PathBuf>> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ifo"))
    {
        return bear_player::dvd::titles(path);
    }
    if path.is_dir() {
        for f in [
            "VIDEO_TS.IFO",
            "video_ts.ifo",
            "VIDEO_TS/VIDEO_TS.IFO",
            "video_ts/video_ts.ifo",
        ] {
            if let Some(v) = bear_player::dvd::titles(&path.join(f)) {
                return Some(v);
            }
        }
    }
    None
}
fn filename(p: &std::path::Path) -> String {
    if p.extension().is_some_and(|e| e == "dvd") {
        return format!(
            "DVD {} · {}",
            p.parent()
                .and_then(|x| x.file_stem())
                .unwrap_or_default()
                .to_string_lossy(),
            p.file_stem().unwrap_or_default().to_string_lossy()
        );
    }
    if bear_player::network::remote(p) {
        return p
            .to_string_lossy()
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("Stream")
            .to_string();
    }
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
// Charge decoding and drawing to the loop budget so expensive frames
// do not incur an additional fixed delay.
fn pace(start: Instant) {
    std::thread::sleep(Duration::from_millis(16).saturating_sub(start.elapsed()))
}
pub fn run(mut p: Player, mut c: WindowCanvas, ctx: sdl2::Sdl, f: Font) -> Result<(), String> {
    let private = std::env::args_os().any(|s| s == "--private");
    let portable = std::env::args_os().any(|s| s == "--portable");
    if !private {
        let old;
        (p.ui.history, old) = History::read(portable);
        // The default device stays if it does not take that many.
        let channels = p.ui.history.channels;
        if channels != p.audio.wanted() {
            let _ = p.audio.switch(None, channels);
        }
        if old {
            p.msg = "Recently played files are no longer kept unless you turn that on under Recent"
                .into();
            p.store()
        }
        if let Some(dir) = p.ui.history.file.as_ref().and_then(|p| p.parent()) {
            let _ = bear_player::set_index_directory(dir.join("indexes"));
            if let Ok(text) = fs::read_to_string(dir.join("bindings.txt")) {
                match bindings::Bindings::parse(&text) {
                    Ok(keys) => p.ui.bindings = keys,
                    Err(e) => p.msg = e,
                }
            }
        }
    }
    let args = std::env::args_os()
        .skip(1)
        .filter(|s| {
            s != "--private" && s != "--portable" && s != "--scan" && s != "--compatibility"
        })
        // Those of a test are not for the player.
        .filter(|_| !cfg!(test))
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    if !args.is_empty() {
        p.ingest(args, true)
    }
    let creator = c.texture_creator();
    p.ui.card = view::capable(&c);
    let mut surface = view::Surface::new(&creator);
    let mut events = ctx.event_pump()?;
    #[cfg(windows)]
    let _timer = modal::Timer::start();
    let video = ctx.video()?;
    let input = video.text_input();
    let mut last = Instant::now();
    let mut activity = last;
    let copied = || -> Result<Option<String>, String> {
        let text = ctx.video()?.clipboard().clipboard_text().ok();
        let text = text.filter(|v| v.len() <= 8192);
        Ok(text.map(|v| v.trim().to_owned()))
    };
    let mut checkpoint = last;
    let mut drawn = false;
    let mut controls = integration::Controls::start(private);
    let mut awake = awake::Awake::default();
    loop {
        let cycle = Instant::now();
        #[cfg(test)]
        restless::beat(&mut p);
        if !controls.tick(&mut p, &mut c) {
            return Ok(());
        }
        awake.update(p.need(), &video);
        p.ui.fit
            .update(&mut c, p.ui.history.size, p.ui.pip.is_some());
        let (w, h) = zoom::size(&c).unwrap_or((1100, 680));
        p.poll_sidecars();
        p.refresh_folder();
        p.ui.servers.poll();
        if let Some(started) = p.ui.updates.poll() {
            if started {
                p.remember();
                return Ok(());
            }
            p.msg = p.ui.updates.message.clone();
        }
        if let Some(message) = p.ui.defaults.poll() {
            p.msg = message;
        }
        p.update_capture(w, h);
        p.update_mend();
        p.answer();
        let typing = matches!(
            p.ui.menu,
            Some(
                Menu::Network
                    | Menu::Find
                    | Menu::Align
                    | Menu::Name
                    | Menu::Search
                    | Menu::Bookmark
            )
        );
        if typing && !input.is_active() {
            input.start()
        } else if !typing && input.is_active() {
            input.stop()
        }
        let full = p.ui.pip.is_none() && c.window().fullscreen_state() != FullscreenType::Off;
        if full != p.ui.full {
            p.ui.full = full;
            p.ui.over = None
        }
        p.point(cycle);
        p.listen(cycle);
        if let Err(e) = view::present(&mut surface, &mut c, &f, &mut p) {
            // Windows takes the card away for a while when it locks the
            // screen or another program fills it. Begin anew until it is back.
            if !drawn {
                return Err(e);
            }
            surface = view::Surface::new(&creator)
        } else {
            drawn = true
        }
        let list = modal::collect(&mut events, &mut || {
            let now = Instant::now();
            p.go_on((now - last).as_secs_f64().min(0.1));
            last = now;
            if view::present(&mut surface, &mut c, &f, &mut p).is_err() {
                surface = view::Surface::new(&creator)
            }
        });
        let mut outputs_changed = false;
        for e in list.into_iter().map(zoom::event) {
            let before = (activity, p.ui.hidden);
            if matches!(
                e,
                Event::MouseMotion { .. }
                    | Event::MouseButtonDown { .. }
                    | Event::MouseWheel { .. }
                    | Event::KeyDown { .. }
            ) {
                activity = Instant::now();
                p.ui.hidden = false;
            }
            match p.media_key(&e, &mut c) {
                Ok(false) => (),
                Ok(true) => continue,
                Err(e) => {
                    p.msg = e;
                    continue;
                }
            }
            let action = match e {
                Event::KeyDown {
                    keycode: Some(K::Escape),
                    ..
                } if p.ui.menu == Some(Menu::Playlist) => Action::Hide,
                Event::KeyDown {
                    keycode: Some(K::Return),
                    ..
                } if p.ui.menu == Some(Menu::Playlist) => {
                    if p.ui
                        .pending_playlist
                        .as_ref()
                        .is_some_and(playlist::Pending::has_local)
                    {
                        Action::Playlist(playlist::Choice::Local)
                    } else {
                        Action::Hide
                    }
                }
                Event::TextInput { text, .. } if p.ui.menu == Some(Menu::Network) => {
                    if p.ui.url.len() + text.len() <= 8192 {
                        p.ui.url.push_str(&text)
                    }
                    continue;
                }
                Event::KeyDown {
                    keycode: Some(k),
                    keymod,
                    ..
                } if p.ui.menu == Some(Menu::Network) => {
                    let ctrl = keymod
                        .intersects(sdl2::keyboard::Mod::LCTRLMOD | sdl2::keyboard::Mod::RCTRLMOD);
                    match k {
                        K::Return => Action::Connect(ctrl),
                        K::Escape => {
                            p.ui.url.clear();
                            Action::Hide
                        }
                        K::Backspace => {
                            if ctrl {
                                p.ui.url.clear()
                            } else {
                                p.ui.url.pop();
                            }
                            continue;
                        }
                        K::V if ctrl => {
                            if let Some(text) = copied()? {
                                p.ui.url = text
                            }
                            continue;
                        }
                        _ => continue,
                    }
                }
                Event::TextInput { text, .. }
                    if matches!(p.ui.menu, Some(Menu::Name | Menu::Search | Menu::Bookmark)) =>
                {
                    p.ui.lib.edit(&text, p.ui.menu.unwrap());
                    p.ui.offset = 0;
                    continue;
                }
                Event::KeyDown {
                    keycode: Some(k), ..
                } if matches!(p.ui.menu, Some(Menu::Name | Menu::Search | Menu::Bookmark)) => {
                    let menu = p.ui.menu.unwrap();
                    match k {
                        K::Backspace => {
                            p.ui.lib.edit("", menu);
                            p.ui.offset = 0;
                            continue;
                        }
                        K::Escape => {
                            if menu == Menu::Search {
                                p.ui.lib.query.clear()
                            }
                            Action::Hide
                        }
                        K::Return if menu == Menu::Search => Action::Hide,
                        K::Return => Action::Store(menu == Menu::Bookmark),
                        _ => continue,
                    }
                }
                Event::TextInput { text, .. } if typing => {
                    if p.ui.sub.query.len() < 160 {
                        p.ui.sub.query.push_str(&text);
                        p.ui.page = 0;
                    }
                    continue;
                }
                Event::KeyDown {
                    keycode: Some(k), ..
                } if typing && k != K::Escape => {
                    if k == K::Backspace {
                        p.ui.sub.query.pop();
                        p.ui.page = 0;
                    }
                    if k == K::Return {
                        p.ui.buttons
                            .iter()
                            .find_map(|(_, a)| {
                                matches!(a, Action::Jump(_) | Action::Sync(_)).then_some(*a)
                            })
                            .unwrap_or(Action::Hide)
                    } else {
                        continue;
                    }
                }
                Event::RenderTargetsReset { .. } | Event::RenderDeviceReset { .. } => {
                    surface = view::Surface::new(&creator);
                    continue;
                }
                Event::Quit { .. } => {
                    p.remember();
                    return Ok(());
                }
                Event::AudioDeviceAdded { iscapture, .. } => {
                    if !iscapture {
                        outputs_changed = true;
                        p.revive()
                    }
                    continue;
                }
                Event::AudioDeviceRemoved {
                    iscapture: false, ..
                } => {
                    outputs_changed = true;
                    continue;
                }
                Event::DropFile { filename, .. } => {
                    p.ingest(vec![filename.into()], false);
                    continue;
                }
                Event::KeyDown {
                    keycode: Some(k),
                    keymod,
                    ..
                } if !keymod
                    .intersects(sdl2::keyboard::Mod::LCTRLMOD | sdl2::keyboard::Mod::RCTRLMOD)
                    && p.dial_key(
                        k,
                        keymod.intersects(
                            sdl2::keyboard::Mod::LSHIFTMOD | sdl2::keyboard::Mod::RSHIFTMOD,
                        ),
                    ) =>
                {
                    continue;
                }
                Event::KeyDown {
                    keycode: Some(k),
                    keymod,
                    ..
                } => {
                    use sdl2::keyboard::Mod;
                    let ctrl = keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
                    // Together they are AltGr, which types letters.
                    let only = ctrl && !keymod.intersects(Mod::LALTMOD | Mod::RALTMOD);
                    if let Some(binding) = p.ui.bindings.lookup(k, ctrl) {
                        binding
                    } else {
                        match k {
                            K::Escape if p.ui.pip.is_some() => Action::Key(K::Y),
                            K::Escape if p.ui.menu.is_some() => Action::Hide,
                            K::Escape if c.window().fullscreen_state() != FullscreenType::Off => {
                                Action::Key(K::F)
                            }
                            K::Escape => {
                                p.remember();
                                return Ok(());
                            }
                            K::Q if only => {
                                p.remember();
                                return Ok(());
                            }
                            K::V if only => {
                                if let Some(text) = copied()?.filter(|v| v.contains("://")) {
                                    p.ui.url = text
                                }
                                Action::Menu(Menu::Network)
                            }
                            _ => p.shortcut(k, keymod),
                        }
                    }
                }
                Event::MouseWheel { y, .. }
                    if y != 0
                        && matches!(p.hit(p.ui.mouse.0, p.ui.mouse.1), Some(Action::Volume)) =>
                {
                    Action::Key(if y > 0 { K::Up } else { K::Down })
                }
                Event::MouseWheel { y, .. }
                    if p.ui.menu.is_none() && p.ui.bindings.wheel(y).is_some() =>
                {
                    p.ui.bindings.wheel(y).unwrap()
                }
                Event::MouseWheel { y, .. } if y != 0 && p.on_film(p.ui.mouse.0, p.ui.mouse.1) => {
                    Action::Key(if y > 0 { K::Up } else { K::Down })
                }
                Event::MouseWheel { y, .. } if p.ui.menu.is_some() && p.roll(y) => continue,
                Event::MouseWheel { y, .. } => {
                    if p.ui.menu.is_some() {
                        // The view limits this to the length of the menu.
                        p.ui.page = p.ui.page.saturating_add_signed(-(y as isize))
                    } else if p.ui.over.unwrap_or(p.ui.facts && !p.ui.full) {
                        // The view limits this to the length of the text.
                        p.ui.scroll = p.ui.scroll.saturating_add_signed(-3 * y as isize)
                    } else {
                        // The view limits this to the length of the list.
                        p.ui.offset = p.ui.offset.saturating_add_signed(-(y as isize))
                    }
                    continue;
                }
                Event::MouseMotion {
                    x, y, mousestate, ..
                } => {
                    p.ui.mouse = (x, y);
                    if mousestate.left() {
                        p.slide(x)
                    } else {
                        p.let_go();
                        if let Some(menu) = p.next_title(x, y)
                            && let Err(e) = p.action(Action::Menu(menu), &mut c)
                        {
                            p.msg = e
                        }
                    }
                    p.pull(x, y);
                    if p.ui.scrub {
                        p.scrub(x)
                    }
                    if p.ui.drag.is_some() {
                        p.ui.hover = match p.hit(x, y) {
                            Some(Action::Track(i)) => Some(i),
                            _ => None,
                        }
                    }
                    continue;
                }
                Event::MouseButtonDown {
                    x,
                    y,
                    clicks,
                    mouse_btn: sdl2::mouse::MouseButton::Left,
                    ..
                } => match p.press_film(x, y, clicks).or_else(|| p.hit(x, y)) {
                    Some(Action::Line) => {
                        p.grab_line((x, y), clicks % 2 == 0);
                        continue;
                    }
                    Some(Action::Slide(dial)) => {
                        p.grab(dial, (x, y), clicks % 2 == 0);
                        continue;
                    }
                    Some(Action::Track(i)) => {
                        p.ui.drag = Some(i);
                        p.ui.hover = Some(i);
                        continue;
                    }
                    Some(Action::Volume) => {
                        let area = p.ui.buttons.iter().find(|b| matches!(b.1, Action::Volume));
                        p.ui.dial = area.map(|(r, _)| (r.x() + 4, r.width() as i32 - 8));
                        p.slide(x);
                        continue;
                    }
                    Some(Action::Seek) => {
                        p.ui.scrub = true;
                        p.scrub(x);
                        continue;
                    }
                    Some(a) => a,
                    None => Action::Hide,
                },
                Event::Window {
                    win_event: sdl2::event::WindowEvent::FocusLost,
                    ..
                } => {
                    p.let_go();
                    continue;
                }
                Event::MouseButtonUp { x, y, .. } => {
                    let drag = p.ui.drag;
                    p.let_go();
                    if let Some(i) = drag
                        && let Some(Action::Track(j)) = p.hit(x, y)
                    {
                        if i != j {
                            p.reorder(i, j);
                            continue;
                        }
                        Action::Track(i)
                    } else {
                        continue;
                    }
                }
                _ => continue,
            };
            if let Err(e) = p.action(action, &mut c) {
                p.msg = e
            }
            if matches!(action, Action::Key(K::Up | K::Down | K::M)) {
                p.watch_volume(true);
                if before.1 {
                    // The volume shows by itself, without all of the controls.
                    (activity, p.ui.hidden) = before
                }
            }
            if matches!(
                action,
                Action::Dialog(_) | Action::Recent(_) | Action::Audio(_) | Action::Track(_)
            ) {
                last = Instant::now();
                activity = last
            }
        }
        if outputs_changed && p.ui.menu == Some(Menu::Devices) {
            p.refresh_devices();
        }
        p.watch_volume(false);
        let now = Instant::now();
        p.ui.hidden = p.ui.pip.is_some()
            || p.ui.full
                && p.playing
                && p.ui.over.is_none()
                && activity.elapsed() > Duration::from_secs(3)
                && p.ui.menu.is_none()
                && p.ui.drag.is_none()
                && !p.ui.scrub;
        ctx.mouse().show_cursor(!p.ui.hidden || p.ui.pip.is_some());
        p.go_on((now - last).as_secs_f64().min(0.1));
        if checkpoint.elapsed() > Duration::from_secs(15) && p.playing {
            p.checkpoint();
            checkpoint = now
        }
        last = now;

        if !p.ui.behind {
            pace(cycle)
        }
    }
}

#[cfg(test)]
pub fn exercise(p: &mut Player, ctx: &sdl2::Sdl) {
    let dir = std::env::temp_dir().join(format!(
        "bear-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    p.ui.history.file = Some(dir.join("history.txt"));
    p.repeat = false;
    p.speed = 1.;
    let mut c = ctx
        .video()
        .unwrap()
        .window("UI test", 1000, 580)
        .hidden()
        .build()
        .unwrap()
        .into_canvas()
        .software()
        .build()
        .unwrap();
    let font = Font::from_bytes(
        fs::read(if cfg!(windows) {
            "C:/Windows/Fonts/segoeui.ttf"
        } else {
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
        })
        .unwrap(),
    )
    .unwrap();
    // The session scan setting belongs to the File menu alone.
    let scan = crate::antivirus::enabled();
    p.ui.menu = Some(Menu::Video);
    p.action(Action::Scan, &mut c).unwrap();
    assert!(p.ui.menu == Some(Menu::Video));
    p.ui.menu = None;
    p.action(Action::Scan, &mut c).unwrap();
    assert_eq!(crate::antivirus::enabled(), scan);
    assert!(bindings::Bindings::parse("Ctrl+J = scan").is_err());
    assert!(bindings::Bindings::parse("WheelDown = scan").is_err());
    let path = dir.join("a.y4m");
    let mut data = b"YUV4MPEG2 W2 H1 Cmono F1:1\n".to_vec();
    for _ in 0..20 {
        data.extend(b"FRAME\n\x10\xeb")
    }
    for name in ["a.y4m", "b.y4m", "c.y4m"] {
        fs::write(dir.join(name), &data).unwrap()
    }
    fs::write(
        dir.join("a.en.srt"),
        "1\n00:00:00,000 --> 00:00:03,000\nExample",
    )
    .unwrap();
    fs::write(dir.join("a.chapters"), "0 Introduction\n00:04 Scene").unwrap();
    p.ingest(vec![dir.clone()], true);
    p.wait_ready();
    modal::exercise(ctx, c.window().id());
    awake::exercise(p, ctx);
    assert_eq!(p.list.len(), 3);
    picture::card_draws_the_same(&ctx.video().unwrap());
    integration::exercise_transport(p, &mut c);
    sidecars::exercise(p, &dir, &mut c);
    let reference = dir.join("double.y4m");
    let mut faster = data.clone();
    let k = faster.windows(3).position(|v| v == b"F1:").unwrap();
    faster[k + 1] = b'2';
    fs::write(&reference, faster).unwrap();
    p.ui.compare.open(reference.clone());
    for time in [0., 3.5, 1., 12., 0.] {
        p.seek(time);
        p.wait_ready();
        let until = Instant::now() + Duration::from_secs(5);
        while !p.ui.compare.poll(time).unwrap() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(1))
        }
        assert_eq!(
            p.ui.compare.reference.as_ref().unwrap().shown,
            Some(((2. * time) as usize).min(19))
        );
        p.action(Action::Key(K::F10), &mut c).unwrap();
        view::draw(&mut c, &font, p).unwrap();
    }
    p.ui.inspector = 0;
    p.action(Action::Key(K::F7), &mut c).unwrap();
    assert!(!p.ui.compare.active());
    fs::remove_file(reference).unwrap();
    assert_eq!(p.cues.len(), 1);
    p.key(K::PageDown);
    assert_eq!(p.pos, 4.);
    p.key(K::PageUp);
    assert_eq!(p.pos, 0.);
    p.action(Action::Jump(0), &mut c).unwrap();
    p.action(Action::Sync(0), &mut c).unwrap();
    assert_eq!(p.ui.sub.anchor, Some((0., 0.)));
    p.action(Action::Style(captions::Setting::Reset), &mut c)
        .unwrap();
    assert!(p.ui.sub.anchor.is_none());
    p.ui.captions
        .push(("Second".into(), vec![(0., 3., "Translation".into())]));
    p.action(Action::Second(Some(1)), &mut c).unwrap();
    p.wait_ready();
    view::draw(&mut c, &font, p).unwrap();
    assert_eq!(p.ui.sub.second, Some(1));
    p.action(Action::Chapter(1), &mut c).unwrap();
    assert_eq!(p.pos, 4.);
    p.wait_ready();
    p.action(Action::Key(K::F8), &mut c).unwrap();
    let started = Instant::now();
    while !p.msg.starts_with("Saved ") {
        p.update_capture(1000, 580);
        assert!(started.elapsed() < Duration::from_secs(5), "{}", p.msg);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .any(|e| extension(&e.path()) == "png")
    );
    p.ui.mouse = (200, 475);
    while p.ui.capture.tile.is_none() {
        p.update_capture(1000, 580);
        assert!(started.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    view::draw(&mut c, &font, p).unwrap();
    p.ui.mouse = (0, 0);
    p.update_capture(1000, 580);
    p.seek(6.);
    p.key(K::Space);
    assert!(p.ui.layout == Layout::Split);
    let creator = c.texture_creator();
    let mut surface = view::Surface::new(&creator);
    c.window_mut().set_size(860, 480).unwrap();
    let press = |p: &mut Player, c: &mut WindowCanvas, wanted: &dyn Fn(&Action) -> bool| {
        let area = p.ui.buttons.iter().rev().find(|b| wanted(&b.1)).unwrap().0;
        let action = p.hit(area.center().x, area.center().y).unwrap();
        assert!(wanted(&action));
        p.action(action, c).unwrap()
    };
    for look in Look::ALL {
        view::present(&mut surface, &mut c, &font, p).unwrap();
        press(p, &mut c, &|a| matches!(a, Action::Menu(Menu::View)));
        view::present(&mut surface, &mut c, &font, p).unwrap();
        press(
            p,
            &mut c,
            &|a| matches!(a, Action::SelectLook(v) if *v == look),
        );
        assert_eq!(p.ui.history.look, look);
        assert!(p.ui.menu.is_none());
        let t = look.theme(None);
        for v in [Layout::Cinema, Layout::Compact, Layout::Split] {
            view::present(&mut surface, &mut c, &font, p).unwrap();
            press(p, &mut c, &|a| matches!(a, Action::View(l) if *l == v));
            view::present(&mut surface, &mut c, &font, p).unwrap();
            let tracks = |p: &Player| p.ui.buttons.iter().any(|b| matches!(b.1, Action::Track(_)));
            assert!(tracks(p) == (v != Layout::Cinema));
            press(p, &mut c, &|a| matches!(a, Action::Details));
            view::present(&mut surface, &mut c, &font, p).unwrap();
            assert!(p.ui.facts && !tracks(p));
            assert!(p.ui.buttons.iter().any(|b| matches!(b.1, Action::Copy)));
            press(p, &mut c, &|a| matches!(a, Action::Details));
            // Direct3D gives the picture away once it is shown.
            if v == Layout::Split && !c.info().name.starts_with("direct3d") {
                view::present(&mut surface, &mut c, &font, p).unwrap();
                let pixel = c
                    .read_pixels(Rect::new(845, 300, 1, 1), PixelFormatEnum::RGB24)
                    .unwrap();
                assert_eq!(pixel, [t.panel.r, t.panel.g, t.panel.b]);
            }
            assert!(!p.playing);
            assert_eq!(p.pos, 6.);
        }
    }
    // Full screen: the controls float, dark in either look.
    p.ui.history.look = Look::Light;
    p.ui.full = true;
    view::present(&mut surface, &mut c, &font, p).unwrap();
    assert!(
        p.ui.buttons
            .iter()
            .all(|b| !matches!(b.1, Action::View(_) | Action::Track(_)))
    );
    press(p, &mut c, &|a| matches!(a, Action::Details));
    view::present(&mut surface, &mut c, &font, p).unwrap();
    p.action(Action::Decode, &mut c).unwrap();
    if crate::engine::isolated::enabled() {
        assert!(!p.ui.history.decode);
        assert_eq!(p.msg, view::DECODE_UNAVAILABLE);
        p.msg.clear();
    } else {
        p.wait_ready();
        // Such video is not for a card, if there is one.
        let facts = p.facts().unwrap();
        assert_eq!(facts.get("Video", "Decoded by"), Some("Processor"));
        p.action(Action::Decode, &mut c).unwrap();
        p.wait_ready();
    }
    p.action(Action::Hide, &mut c).unwrap();
    assert_eq!(p.facts().unwrap().get("Video", "Decoded by"), None);
    assert!(p.ui.buttons.iter().any(|b| matches!(b.1, Action::Copy)));
    press(p, &mut c, &|a| matches!(a, Action::ToggleQueue));
    view::present(&mut surface, &mut c, &font, p).unwrap();
    assert!(p.ui.buttons.iter().any(|b| matches!(b.1, Action::Track(_))));
    press(p, &mut c, &|a| matches!(a, Action::ToggleQueue));
    press(p, &mut c, &|a| matches!(a, Action::Menu(Menu::Main)));
    view::present(&mut surface, &mut c, &font, p).unwrap();
    press(p, &mut c, &|a| matches!(a, Action::Menu(Menu::Audio)));
    view::present(&mut surface, &mut c, &font, p).unwrap();
    press(p, &mut c, &|a| matches!(a, Action::Menu(Menu::Main)));
    p.action(Action::Hide, &mut c).unwrap();
    let (left, width, _) = p.ui.track;
    assert!(left > 40);
    p.scrub(left + width / 2);
    assert!((p.pos - 10.).abs() < 0.1);
    p.seek(6.);
    p.ui.full = false;
    p.ui.history.look = Look::Dark;
    view::present(&mut surface, &mut c, &font, p).unwrap();
    let facts = p.loader.details().unwrap();
    assert_eq!(facts.get("File", "Name"), Some("a.y4m"));
    assert_eq!(facts.get("Video", "Picture size"), Some("2 × 1"));
    p.action(Action::Menu(Menu::Defaults), &mut c).unwrap();
    for group in 0..associations::GROUPS.len() {
        p.action(Action::Group(group), &mut c).unwrap();
        view::present(&mut surface, &mut c, &font, p).unwrap();
        let mut visible = 0;
        for (r, a) in &p.ui.buttons {
            if let Action::FileType(i) = a {
                assert_eq!(associations::TYPES[*i].group, group);
                assert!(
                    matches!(p.hit(r.center().x,r.center().y),Some(Action::FileType(j)) if j==*i)
                );
                visible += 1;
            }
        }
        assert_eq!(
            visible,
            associations::TYPES
                .iter()
                .filter(|t| t.group == group)
                .count()
        );
        let first = p.hit(80, 160).unwrap();
        assert!(matches!(first, Action::FileType(_)));
        p.action(first, &mut c).unwrap();
        assert_eq!(p.ui.defaults.selected.len(), group + 1);
    }
    p.action(Action::Hide, &mut c).unwrap();
    p.action(Action::Menu(Menu::Defaults), &mut c).unwrap();
    assert!(p.ui.defaults.selected.is_empty());
    assert!(!p.ui.defaults.busy());
    p.action(Action::Hide, &mut c).unwrap();
    c.window_mut().set_size(1100, 680).unwrap();
    view::present(&mut surface, &mut c, &font, p).unwrap();
    let before = p.volume;
    let area =
        p.ui.buttons
            .iter()
            .find(|b| matches!(b.1, Action::Volume))
            .unwrap()
            .0;
    assert!(matches!(
        p.hit(area.center().x, area.center().y),
        Some(Action::Volume)
    ));
    p.ui.dial = Some((area.x(), area.width() as i32));
    p.slide(area.right() + 50);
    assert_eq!(p.volume, LOUDEST);
    p.slide(area.x() + area.width() as i32 * 2 / 3 + 1);
    assert_eq!(p.volume, 1.);
    // The keys go on from there in steps, up to the same end.
    for (key, count, end) in [(K::Up, 3, 1.15), (K::Up, 30, LOUDEST), (K::Down, 10, 1.)] {
        for _ in 0..count {
            p.action(Action::Key(key), &mut c).unwrap()
        }
        assert_eq!(p.volume, end)
    }
    p.slide(area.left() - 50);
    assert_eq!(p.volume, 0.);
    p.volume = before;
    p.ui.dial = None;
    c.window_mut().set_size(1000, 580).unwrap();
    for m in [
        Menu::Disc,
        Menu::Servers,
        Menu::Files,
        Menu::Updates,
        Menu::Recent,
        Menu::Library,
        Menu::Search,
        Menu::Saved,
        Menu::Tabs,
        Menu::AddTo,
        Menu::Marks,
        Menu::Audio,
        Menu::Sound,
        Menu::Devices,
        Menu::Subtitles,
        Menu::Style,
        Menu::Find,
        Menu::Align,
        Menu::Secondary,
        Menu::Video,
        Menu::Chapters,
        Menu::Color,
        Menu::View,
        Menu::Size,
        Menu::Play,
    ] {
        p.action(Action::Menu(m), &mut c).unwrap();
        view::draw(&mut c, &font, p).unwrap();
        // Everything keeps its place when the interface is larger. Letters
        // may be a little narrower.
        let small: Vec<_> = p.ui.buttons.iter().map(|b| b.0).collect();
        c.window_mut().set_size(1500, 870).unwrap();
        zoom::with(1.5, || view::draw(&mut c, &font, p)).unwrap();
        assert_eq!(small.len(), p.ui.buttons.len());
        for (a, (b, _)) in small.into_iter().zip(&p.ui.buttons) {
            let far = |a: i32, b: i32| (a - b).abs() > 12;
            assert!(
                !far(a.x(), b.x()) && !far(a.right(), b.right()),
                "{a:?} {b:?}"
            );
            assert_eq!((a.y(), a.height()), (b.y(), b.height()));
        }
        c.window_mut().set_size(1000, 580).unwrap();
    }
    let has_marker = |p: &Player, key| {
        p.ui.buttons
            .iter()
            .any(|(_, a)| matches!(a, Action::Key(k) if *k == key))
    };
    for live in [false, true] {
        p.media.as_mut().unwrap().live = live;
        view::draw(&mut c, &font, p).unwrap();
        for k in [K::LeftBracket, K::RightBracket] {
            assert_eq!(has_marker(p, k), !live);
        }
    }
    p.media.as_mut().unwrap().live = false;
    p.action(Action::Menu(Menu::Devices), &mut c).unwrap();
    // A redraw must only use the saved list, even if actual devices differ.
    p.ui.output_devices = vec!["Front".into(), "Rear".into()];
    p.let_go();
    view::draw(&mut c, &font, p).unwrap();
    let buttons: Vec<_> =
        p.ui.buttons
            .iter()
            .filter_map(|(_, action)| {
                if let Action::Device(i) = action {
                    Some(*i)
                } else {
                    None
                }
            })
            .collect();
    assert_eq!(buttons, [None, Some(0), Some(1)]);
    p.ui.menu = None;
    dials::exercise(p, &mut c, &font);
    keys::exercise(p, &mut c, &font);
    p.action(Action::Menu(Menu::Disc), &mut c).unwrap();
    p.ui.disc_picture = Some(bear_player::dvd::MenuPicture::still(
        160,
        120,
        vec![80; 160 * 120 * 3],
        vec![(2, [40, 30, 120, 90])],
    ));
    view::draw(&mut c, &font, p).unwrap();
    assert!(matches!(p.hit(330, 317), Some(Action::DiscButton(2))));
    assert!(matches!(p.hit(30, 90), Some(Action::Hide)));
    p.ui.menu = None;
    p.ui.disc_picture = None;
    let size = c.window().size();
    p.action(Action::Key(K::Y), &mut c).unwrap();
    assert!(p.ui.pip.is_some());
    p.action(Action::Key(K::Y), &mut c).unwrap();
    assert_eq!(c.window().size(), size);
    p.ui.hidden = true;
    view::draw(&mut c, &font, p).unwrap();
    assert!(p.ui.buttons.is_empty());
    p.ui.hidden = false;
    p.reorder(0, 2);
    assert_eq!(p.list[p.idx], path);
    for ext in ["pls", "m3u", "m3u8"] {
        let dest = dir.join(format!("saved.{ext}"));
        files::save(&dest, &p.list).unwrap();
        assert_eq!(playlist(&dest, &fs::read_to_string(&dest).unwrap()), p.list)
    }
    p.load(0);
    p.load(2);
    p.wait_ready();
    assert_eq!(p.pos, 6.);
    // Positions are kept for this session, but stored only on request.
    p.action(Action::Accent(Some(2)), &mut c).unwrap();
    assert!(!dir.join("history.txt").exists());
    p.action(Action::Remember(true), &mut c).unwrap();
    let persisted = fs::read_to_string(dir.join("history.txt")).unwrap();
    assert!(persisted.starts_with("6\t"));
    let settings = fs::read_to_string(dir.join("settings.txt")).unwrap();
    assert!(settings.contains("accent=2") && settings.contains("recent=on"));
    p.ui.lib.input = "Scene".into();
    p.save_named(true).unwrap();
    p.discover();
    assert_eq!(p.ui.lib.marks[0].2, 6.);
    p.ui.lib.input = "My queue".into();
    p.ui.lib.smart = false;
    p.save_named(false).unwrap();
    p.ui.lib.input = "Episodes".into();
    p.ui.lib.smart = true;
    p.ui.lib.filter = 2;
    p.save_named(false).unwrap();
    fs::write(dir.join("d.y4m"), &data).unwrap();
    let n =
        p.ui.lib
            .saved
            .iter()
            .position(|p| extension(p) == "smart")
            .unwrap();
    p.open_saved(n).unwrap();
    p.wait_ready();
    assert_eq!(p.list.len(), 4);
    p.close_tab(1);
    p.wait_ready();
    assert_eq!(p.list.len(), 3);
    assert_eq!(p.list[p.idx], path);
    p.toggle_watch();
    let start = Instant::now();
    while !p.list.iter().any(|v| filename(v) == "d.y4m") {
        p.refresh_folder();
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    p.toggle_watch();
    p.list.truncate(3);
    p.action(Action::Key(K::X), &mut c).unwrap();
    let mut visited = vec![p.idx];
    for _ in 0..2 {
        p.advance(false);
        assert!(!visited.contains(&p.idx));
        visited.push(p.idx)
    }
    p.previous();
    assert_eq!(p.idx, visited[1]);
    p.key(K::R);
    p.key(K::R);
    assert!(p.ui.repeat_all && !p.repeat);
    p.clear();
    p.ui = Desktop::default();
    let image = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .find(|e| extension(&e.path()) == "png")
        .unwrap()
        .path();
    p.ingest(vec![image.clone(), image], true);
    p.wait_ready();
    assert_eq!(p.media.as_ref().unwrap().duration(), 5.);
    p.action(Action::Key(K::I), &mut c).unwrap();
    p.wait_ready();
    assert_eq!(p.media.as_ref().unwrap().duration(), 10.);
    p.tick(10.1).unwrap();
    p.wait_ready();
    assert_eq!(p.idx, 1);
    let films = ["a", "b", "c"].map(|n| dir.join(format!("{n}.y4m")));
    library::exercise(p, &mut c, &font, films.to_vec());
    playlist::exercise(p, &mut c, &font, &dir);
    p.clear();
    p.ui = Desktop::default();
    let wave = dir.join("song.wav");
    let mut bytes = b"RIFF".to_vec();
    bytes.extend(9636u32.to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend([1, 0, 1, 0]);
    bytes.extend(48000u32.to_le_bytes());
    bytes.extend(96000u32.to_le_bytes());
    bytes.extend([2, 0, 16, 0]);
    bytes.extend(b"data");
    bytes.extend(9600u32.to_le_bytes());
    bytes.extend([17u8; 9600]);
    fs::write(&wave, bytes).unwrap();
    let mut cover = Vec::new();
    bear_player::png::encode(&mut cover, 1, 1, &[10, 20, 30]).unwrap();
    fs::write(dir.join("cover.png"), cover).unwrap();
    p.ingest(vec![wave.clone()], true);
    p.wait_ready();
    assert_eq!(
        p.media.as_ref().unwrap().art.as_ref().unwrap().data,
        [10, 20, 30]
    );
    view::draw(&mut c, &font, p).unwrap();
    p.wait_ready();
    p.sound.delay = 50;
    p.seek(0.);
    p.wait_ready();
    let m = p.media.as_ref().unwrap();
    assert_eq!(m.sample(2399), Some([0.; 2]));
    assert_ne!(m.sample(2400), Some([0.; 2]));
    p.sound.delay = -50;
    p.seek(0.);
    p.wait_ready();
    let m = p.media.as_ref().unwrap();
    assert_eq!(m.sample(2400), Some([0.; 2]));
    assert_ne!(m.sample(0), Some([0.; 2]));
    p.sound.delay = 0;
    p.seek(0.);
    p.wait_ready();
    for _ in 0..2000 {
        p.key(K::Space);
        let before = (p.pos, p.head, p.audio.size());
        p.tick(0.1).unwrap();
        assert_eq!(before, (p.pos, p.head, p.audio.size()));
        p.key(K::Space);
    }
    p.clear();
    for fade in [0, 1] {
        p.fade = fade;
        p.ingest(vec![wave.clone(), wave.clone()], true);
        p.wait_ready();
        let start = Instant::now();
        while !p.next_ready() {
            p.preload();
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
        p.tick(0.).unwrap();
        assert_eq!(p.idx, 1);
        assert!(p.queued() > 0);
        if fade == 1 {
            assert!((p.head - 0.05).abs() < 0.001)
        } else {
            assert_eq!(p.head, 0.)
        }
        p.clear();
        assert!(p.facts().is_none());
    }
    p.fade = 0;
    if let Some(path) = std::env::var_os("BEAR_TEST_MOVIE") {
        p.ingest(vec![path.into()], true);
        p.wait_ready();
        p.tick(0.04).unwrap();
        p.key(K::Space);
        p.seek(0.32);
        p.wait_ready();
        p.tick(0.04).unwrap();
        assert_eq!(p.pos, 0.32);
        p.wait_ready();
        let frame = p.media.as_ref().unwrap().frames[0].clone();
        p.action(Action::Audio(1), &mut c).unwrap();
        p.wait_ready();
        assert_eq!(p.ui.audio_index, 1);
        p.action(Action::Subtitle(0), &mut c).unwrap();
        assert_eq!(p.cues[0].2.trim(), "Bear test");
        assert!(!p.playing);
        assert_eq!(p.pos, 0.32);
        p.wait_ready();
        assert!(p.media.as_ref().unwrap().frames[0] == frame);
        p.key(K::Space);
        p.tick(0.04).unwrap();
        assert!(p.head > 0.32);
        p.seek(0.04);
        p.wait_ready();
        p.clear();
    }
    #[cfg(unix)]
    {
        use std::io::{Seek, SeekFrom, Write};
        let big = dir.join("large.rf64");
        let mut f = fs::File::create(&big).unwrap();
        let len = (1u64 << 32) + 131072;
        f.write_all(b"RF64\xff\xff\xff\xffWAVEds64\x1c\0\0\0")
            .unwrap();
        for n in [len + 72, len, len / 2] {
            f.write_all(&n.to_le_bytes()).unwrap()
        }
        f.write_all(b"\0\0\0\0fmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\xff\xff\xff\xff").unwrap();
        f.set_len(80 + len).unwrap();
        f.seek(SeekFrom::Start(80 + (1u64 << 32) + 16000)).unwrap();
        f.write_all(&16384i16.to_le_bytes()).unwrap();
        drop(f);
        p.ingest(vec![big], true);
        p.wait_ready();
        p.tick(0.1).unwrap();
        assert!(p.playing);
        p.key(K::Space);
        let t = (1u64 << 32) as f64 / 16000. + 1.;
        p.seek(t);
        p.wait_ready();
        p.tick(0.3).unwrap();
        assert_eq!(p.pos, t);
        let m = p.media.as_mut().unwrap();
        assert!(m.is_streaming());
        assert_eq!(m.sample((t * 8000.) as usize).unwrap(), [0.5; 2]);
        assert!(m.samples.len() <= 32768);
        p.key(K::Space);
        p.tick(0.1).unwrap();
        assert!(p.head > t);
        p.key(K::Space);
        p.seek(2.);
        p.tick(0.2).unwrap();
        assert_eq!(p.pos, 2.);
        p.clear();
        // Exercise the real pause/seek loop with video frames on both
        // sides of 2^32, without allocating four GiB on a CI runner.
        let movie = dir.join("big.y4m");
        let mut f = fs::File::create(&movie).unwrap();
        let header = b"YUV4MPEG2 W2 H1 F25:1 Cmono\n";
        f.write_all(header).unwrap();
        f.write_all(b"FRAME\n\x10\x10").unwrap();
        let frame = 1usize << 29;
        f.seek(SeekFrom::Start(header.len() as u64 + 8 * frame as u64))
            .unwrap();
        f.write_all(b"FRAME\n\xeb\xebFRAME\n\x10\x10").unwrap();
        drop(f);
        p.ingest(vec![movie], true);
        p.wait_ready();
        p.key(K::Space);
        let t = frame as f64 / 25.;
        p.seek(t);
        p.wait_ready();
        p.tick(1.).unwrap();
        assert_eq!(p.pos, t);
        let m = p.media.as_mut().unwrap();

        assert_eq!(m.frames, [vec![255; 6]]);
        p.key(K::Space);
        p.wait_ready();
        p.tick(0.041).unwrap();
        p.wait_ready();
        let m = p.media.as_mut().unwrap();

        assert_eq!(m.frames, [vec![0; 6]]);
        p.seek(0.);
        p.wait_ready();
        p.clear()
    }
    fs::remove_dir_all(dir).unwrap()
}

#[test]
#[ignore = "requires the movie generated by tests/soak.py and SDL dummy drivers"]
fn movie_soak() -> Result<(), String> {
    fn checksum(bytes: &[u8]) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        bytes.hash(&mut hash);
        hash.finish()
    }
    let (mut p, mut canvas, _ctx, font) = initialize()?;
    let creator = canvas.texture_creator();
    let mut surface = view::Surface::new(&creator);
    let file = PathBuf::from(std::env::var_os("BEAR_SOAK").expect("set BEAR_SOAK"));
    let info = fs::metadata(&file).unwrap();
    assert!(info.len() > 1 << 32);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert!(info.blocks() * 512 >= info.len());
    }
    p.ingest(vec![file], true);
    p.wait_ready();
    let m = p.media.as_ref().ok_or_else(|| p.msg.clone())?;
    assert!(m.is_streaming() && !m.samples.is_empty());
    assert!((m.duration() - 274.).abs() < 0.1 && m.fps == 20.);
    let mut seen = vec![];
    let start = Instant::now();
    let mut previous = start;
    let mut longest = Duration::ZERO;
    let mut paused = false;
    while p.playing {
        let now = Instant::now();
        assert!(
            start.elapsed().as_secs() < 320,
            "playback stalled at {}",
            p.pos
        );
        longest = longest.max(now - previous);
        p.tick((now - previous).as_secs_f64())?;
        previous = now;
        if !p.playing {
            break;
        }

        p.prepare_video()?;
        let m = p.media.as_ref().unwrap();
        let i = m.shown.unwrap();
        assert_eq!(i, m.timeline.frame(p.pos, m.fps));
        assert_eq!(m.dropped, 0);
        if seen.last().is_none_or(|&(n, _)| n != i) {
            seen.push((i, checksum(&m.frames[0])));
        }
        view::present(&mut surface, &mut canvas, &font, &mut p)?;
        if !paused && p.pos >= 135. {
            paused = true;
            p.key(K::Space);
            let before = (p.pos, p.head, p.audio.size());
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(50));
                p.tick(0.05)?;
                assert_eq!(before, (p.pos, p.head, p.audio.size()));
            }
            p.key(K::Space);
            previous = Instant::now();
        }
        if !p.ui.behind {
            pace(now);
        }
    }
    eprintln!(
        "{} frames displayed in {:?}, longest tick gap {:?}",
        seen.len(),
        start.elapsed(),
        longest
    );
    assert!(paused && seen.len() == 5480 && seen.last().unwrap().0 == 5479);
    assert!(longest < Duration::from_secs(1));
    assert!(seen.windows(2).all(|w| w[1].0 == w[0].0 + 1));
    for n in [seen.len() - 10, seen.len() / 3, seen.len() - 5, 0] {
        let (index, expected) = seen[n];
        let target = (index as f64 + 0.1) / 20.;
        let now = Instant::now();
        p.seek(target);
        p.wait_ready();
        p.tick(0.05)?;
        assert_eq!(p.pos, target);
        let m = p.media.as_mut().unwrap();

        assert_eq!(checksum(&m.frames[0]), expected);
        view::present(&mut surface, &mut canvas, &font, &mut p)?;
        eprintln!("paused seek to {target} s in {:?}", now.elapsed());
        p.key(K::Space);
        for _ in 0..5 {
            p.tick(0.02)?;
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(p.pos > target && p.playing);
        p.key(K::Space);
    }
    Ok(())
}

#[test]
#[ignore = "two-hour continuous desktop playback, set BEAR_SOAK to the dense fixture"]
fn endurance() -> Result<(), String> {
    let (mut p, mut canvas, _ctx, font) = initialize()?;
    let creator = canvas.texture_creator();
    let mut surface = view::Surface::new(&creator);
    p.ingest(
        vec![PathBuf::from(std::env::var_os("BEAR_SOAK").unwrap())],
        true,
    );
    p.wait_ready();
    p.repeat = true;
    let start = Instant::now();
    let mut previous = start;
    let mut last_frame = None;
    let mut changes = 0u64;
    let mut report = 0;
    let mut progress = start;
    let seconds = std::env::var("BEAR_ENDURANCE_SECONDS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(7200);
    while start.elapsed().as_secs() < seconds {
        let now = Instant::now();
        p.tick((now - previous).as_secs_f64())?;
        previous = now;
        p.prepare_video()?;
        let m = p.media.as_ref().unwrap();
        if let Some(i) = m.shown
            && last_frame != Some(i)
        {
            if let Some(j) = last_frame {
                assert_eq!(i, (j + 1) % 5480);
            }
            changes += 1;
            last_frame = Some(i);
            progress = now;
        }
        assert!(p.playing && progress.elapsed() < Duration::from_secs(5));
        assert_eq!(m.dropped, 0);
        assert_eq!(m.recovered, 0);
        if start.elapsed().as_secs() >= report {
            let rss = fs::read_to_string("/proc/self/status")
                .ok()
                .and_then(|s| {
                    s.lines()
                        .find(|v| v.starts_with("VmRSS"))
                        .map(str::to_owned)
                })
                .unwrap_or_default();
            eprintln!(
                "{}s {changes} frames, {} stalls, {rss}",
                start.elapsed().as_secs(),
                m.stalls
            );
            report += 60;
        }
        view::present(&mut surface, &mut canvas, &font, &mut p)?;
        if !p.ui.behind {
            pace(now)
        }
    }
    assert!(changes >= seconds * 18);
    Ok(())
}
#[test]
#[ignore = "writes a temporary 150 MB Y4M file and requires dummy SDL drivers"]
fn display_matrix() -> Result<(), String> {
    use std::io::Write;
    let (mut p, mut c, _ctx, font) = initialize()?;
    let creator = c.texture_creator();
    let mut surface = view::Surface::new(&creator);
    let dir = std::env::temp_dir().join(format!("bear-display-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("test.y4m");
    let mut total = 0;
    for (w, h) in [(1280, 720), (1920, 1080), (3840, 2160)] {
        for fps in [24, 25, 30, 50, 60, 120] {
            {
                let mut f = fs::File::create(&path).unwrap();
                writeln!(f, "YUV4MPEG2 W{w} H{h} F{fps}:1 C420").unwrap();
                let mut buf = vec![128; w * h * 3 / 2];
                for i in 0..12 {
                    buf[..w * h].fill(16 + i * 16);
                    f.write_all(b"FRAME\n").unwrap();
                    f.write_all(&buf).unwrap();
                }
            }
            p.ingest(vec![path.clone()], true);
            p.wait_ready();
            assert_eq!(p.media.as_ref().unwrap().fps, fps as f64);
            let start = Instant::now();
            let mut before = start;
            let mut n = 0;
            while p.playing {
                let t = Instant::now();
                p.tick((t - before).as_secs_f64())?;
                before = t;
                if !p.playing {
                    break;
                }
                p.prepare_video()?;
                let m = p.media.as_ref().unwrap();
                assert_eq!(m.dropped, 0);
                if m.shown == Some(n) {
                    assert_eq!(m.frames[0][0], ((n * 16 * 298 + 128) >> 8) as u8);
                    view::present(&mut surface, &mut c, &font, &mut p)?;
                    n += 1;
                }
                assert!(start.elapsed().as_secs() < 30);
                if !p.ui.behind {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            assert_eq!(n, 12);
            total += n;
            eprintln!(
                "{w}x{h} {fps} fps source, {:.1} fps presented",
                n as f64 / start.elapsed().as_secs_f64()
            );
            p.clear();
        }
    }
    assert_eq!(total, 216);
    fs::remove_dir_all(dir).unwrap();
    Ok(())
}

#[test]
#[ignore = "writes a complete 10 or 25 GB moving Y4M movie. Use an empty temporary directory"]
fn dense_movie() -> Result<(), String> {
    use std::io::Write;
    let gb = std::env::var("BEAR_DENSE_GB")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(10);
    assert!(matches!(gb, 0 | 1 | 10 | 25));
    let (w, h) = (1920usize, 1080usize);
    let size = w * h * 3 / 2;
    let target = (gb * 1_000_000_000).max(128_000_000);
    let count = target.div_ceil(size);
    let path = std::env::temp_dir().join(format!("bear-dense-{}-{gb}.y4m", std::process::id()));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let mut file = fs::File::create_new(&path).map_err(|e| e.to_string())?;
    let _guard = Cleanup(path.clone());
    writeln!(file, "YUV4MPEG2 W{w} H{h} F50:1 C420").map_err(|e| e.to_string())?;
    let mut frame = vec![128; size];
    // Move a luminance ramp diagonally. Each frame also carries its index
    // in the first four pixels for seek and sequential presentation checks.
    for (i, pixel) in frame[..w * h].iter_mut().enumerate() {
        *pixel = 16 + ((i % w + i / w) % 220) as u8;
    }
    for i in 0..count {
        frame[..w * h].rotate_left(w + 1);
        for k in 0..4 {
            frame[k] = 16 + ((i >> (4 * k)) & 15) as u8 * 12;
        }
        file.write_all(b"FRAME\n")
            .and_then(|_| file.write_all(&frame))
            .map_err(|e| e.to_string())?;
    }
    file.sync_all().map_err(|e| e.to_string())?;
    let meta = file.metadata().unwrap();
    drop(file);
    assert!(meta.len() >= target as u64);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert!(meta.blocks() * 512 >= meta.len());
    }
    eprintln!("Dense movie {} bytes, {count} frames", meta.len());
    let (mut p, mut canvas, _ctx, font) = initialize()?;
    let creator = canvas.texture_creator();
    let mut surface = view::Surface::new(&creator);
    p.ingest(vec![path], true);
    p.wait_ready();
    let check = |p: &Player, n: usize| {
        let m = p.media.as_ref().unwrap();
        assert_eq!(m.shown, Some(n));
        assert_eq!(m.dropped, 0);
        for k in 0..4 {
            assert_eq!(
                m.frames[0][k * 3],
                ((((n >> (4 * k)) & 15) * 12 * 298 + 128) >> 8) as u8
            );
        }
    };
    let start = Instant::now();
    let mut previous = start;
    let mut expected = 0;
    while p.playing {
        let now = Instant::now();
        p.tick((now - previous).as_secs_f64())?;
        previous = now;
        if !p.playing {
            break;
        }
        p.prepare_video()?;
        if p.media.as_ref().unwrap().shown == Some(expected) {
            check(&p, expected);
            view::present(&mut surface, &mut canvas, &font, &mut p)?;
            expected += 1;
            if expected == count / 2 {
                p.key(K::Space);
                let t = p.pos;
                std::thread::sleep(Duration::from_millis(200));
                p.tick(0.2)?;
                assert_eq!(t, p.pos);
                p.key(K::Space);
                previous = Instant::now();
            }
        }
        if !p.ui.behind {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(start.elapsed().as_secs() < 1200);
    }
    assert_eq!(expected, count);
    for n in [count - 1, 0, count / 2, count - 4, 1] {
        p.seek(n as f64 / 50.);
        p.wait_ready();
        check(&p, n);
        let t = p.pos;
        p.tick(0.2)?;
        assert_eq!(t, p.pos);
    }
    p.key(K::Space);
    p.tick(0.005)?;
    assert!(p.pos > 0.02);
    eprintln!(
        "Presented {expected} frames in {:?}, pause, seek and resume passed",
        start.elapsed()
    );
    Ok(())
}
