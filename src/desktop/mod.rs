//! Own desktop state, queue operations and file selection for the player.
use super::*;
use bear_player::system::read_text;
mod commands;
mod events;
pub use events::run;
#[cfg(test)]
mod exercise;
#[cfg(test)]
pub use exercise::exercise;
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
    Hevc(mend::Prompt),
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
    /// The requested depth and playback generation when the menu opened.
    Repair(mend::Choice),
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
            Ok(mut v) if d == Dialog::Healthy => self.repair(file, v.remove(0)),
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

#[cfg(test)]
mod soak;
