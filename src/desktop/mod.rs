//! Own desktop state, queue operations and file selection for the player.
use super::*;
use bear_player::system::read_text;
mod cascade;
mod choices;
mod commands;
mod editor;
mod events;
mod sound;
pub use events::run;
mod access;
mod analysis;
mod associations;
mod awake;
mod bindings;
mod captions;
mod capture;
#[allow(
    unsafe_code,
    reason = "OpenGL and Direct3D are driven through C functions and raw handles"
)]
mod card;
mod compare;
mod decoder;
mod deinterlace;
mod diagnostics;
mod dials;
#[cfg(test)]
pub(crate) mod exercise;
pub mod files;
mod focus;
mod gallery;
mod health;
mod help;
mod integration;
mod job;
mod keys;
mod library;
mod look;
mod manual;
mod mend;
mod modal;
mod palette;
mod picker;
pub(super) mod picture;
mod playing;
mod playlist;
mod pointer;
mod preferences;
mod preload;
#[cfg(test)]
mod restless;
mod scroll;
mod segment;
mod selection;
mod sequence;
mod session;
mod storage;
mod tiles;
mod viewer;
mod window;
use look::Look;
mod sidecars;
mod signature;
mod slideshow;
mod updates;
mod upnp;
mod view;
pub(crate) mod zoom;
use files::{Dialog, History};
#[cfg(not(windows))]
mod icon;
#[cfg(not(windows))]
use icon::ICON;
#[cfg(not(windows))]
pub use icon::icon;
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
    Context(Option<usize>),
    Disc,
    Servers,
    Network,
    Playlist,
    Files,
    Hevc(mend::Prompt),
    Library,
    Continue,
    Search,
    Commands,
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
    Decoder(u64),
    Chapters,
    Color,
    Size,
    View,
    Play,
    Repeat,
    Unsaved,
    Defaults,
    Help,
    Diagnostics,
    Preferences(preferences::Page),
    Photograph,
    Guide,
    About,
    Updates,
}
/// Playback can advance to another file while the dialog is open.
struct Asking {
    target: library::SaveTarget,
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
    pub retry: Option<f64>,
    /// Where it began, and where the file was opened again.
    pub from: f64,
    pub place: f64,
}
#[derive(Clone, Copy)]
enum Action {
    /// Leaves the menu as it is. In a menu, a heading or a line.
    Keep,
    PasteAddress,
    Quit,
    SelectAll,
    CycleAudio,
    Navigate(bool),
    CloseCurrent,
    PhotoZoom(K),
    Field,
    RunCommand(usize),
    Scroll(usize, usize, usize),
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
    Choose(choices::Kind, usize),
    Adjust(picture::Adjustment),
    Key(K),
    Tab(Option<usize>),
    CloseTab(usize),
    Revision(bool),
    ReopenTab,
    Resolve(library::Decision),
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
    FinishSound(bool),
    Device(Option<usize>),
    Channels(u8),
    Chapter(usize),
    Subtitle(usize),
    Second(Option<usize>),
    Edit(captions::Edit),
    ResetTiming,
    Jump(usize),
    Sync(usize),
    Accent(Option<usize>),
    Size(Option<usize>),
    SelectLook(Look),
    Details,
    Copy,
    Report,
    OpenDiagnostics,
    Manual(manual::Target),
    Segment,
    Analyze(analysis::Change),
    Gallery(gallery::Command),
    Preference(preferences::Change),
    Page(usize),
    Pixels,
    Recovery,
    RestoreQueue,
    DiscardQueue,
    Reload,
    /// The requested depth and playback generation when the menu opened.
    Repair(mend::Choice),
    Remember(bool),
    Card,
    Decode,
    Consent(u64, bool),
    CancelDecoder(u64),
    SkipMissing,
    Group(usize),
    FileType(usize),
    ApplyDefaults,
    CheckUpdate,
    DownloadUpdate,
    InstallUpdate,
    ReleasePage,
    ReleaseNotes,
    SigningDetails,
    CopyFingerprint,
    ResetSelection,
    ToggleQueue,
    Hide,
    Remove,
    Track(usize),
    Seek,
    Interval,
    /// Seconds forward, or back.
    Skip(i32),
    Volume,
    Clear,
    Forget,
}
/// Window size, position and always-on-top state before picture in picture.
type SavedWindow = ((u32, u32), (i32, i32), bool);

#[derive(Default)]
pub struct Desktop {
    decoder: decoder::Decoder,
    defaults: associations::Picker,
    tooltip: view::tooltip::Hover,
    feedback: view::feedback::Feedback,
    updates: updates::Updates,
    notes: updates::Notes,
    signing_details: bool,
    folder: diagnostics::Folder,
    manual: manual::Manual,
    disc: Vec<bear_player::dvd::Destination>,
    disc_revision: u64,
    navigation: bear_player::dvd::Navigation,
    disc_picture: Option<bear_player::dvd::MenuPicture>,
    servers: upnp::Browser,
    url: String,
    editor: editor::Editor,
    commands: palette::Commands,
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
    audition: Option<sound::Snapshot>,
    capture: capture::Capture,
    pub(super) adaptive: deinterlace::Adaptive,
    pub(super) behind: bool,
    pub(super) picture: picture::Picture,
    /// The colours that the graphics card can convert.
    pub(super) card: bear_player::Card,
    /// The SDL software renderer can reduce pictures during colour conversion.
    software: bool,
    #[cfg(windows)]
    pub(super) d3d11: bool,
    pip: Option<SavedWindow>,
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
    placement: window::Placement,
    appearance: Option<std::sync::mpsc::SyncSender<()>>,
    #[cfg(any(windows, test))]
    title_bar_dark: Option<bool>,
    collapsed: bool,
    offset: usize,
    scrolling: Option<scroll::Drag>,
    rows: selection::Rows,
    context: (i32, i32),
    drag: Option<usize>,
    hover: Option<usize>,
    menu: Option<Menu>,
    /// Owner of the last complete set of pointer targets.
    input_owner: Option<Menu>,
    labels: access::Labels,
    keyboard: focus::Focus,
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
    /// Left end, width and top of the seek or interval track.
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
    /// Layout, sound, defaults and preference option groups.
    pills: [dials::Pill; 5],
    caption_pills: [dials::Pill; captions::Field::ALL.len()],
    beside: dials::Beside,
    pub rescue: Rescue,
    pub(crate) health: health::Health,
    session: session::Session,
    storage: storage::Storage,
    pub(crate) analysis: analysis::Analysis,
    segment: segment::Segment,
    pub(crate) tiles: tiles::Tiles,
    preferences: preferences::Preferences,
    gallery: gallery::Gallery,
    pub(crate) preload: preload::Preload,
    /// The file dialog that is open.
    asking: Option<Asking>,
    /// The address goes to the end of the queue.
    append: bool,
    /// When the levels last fell, and those that stand in the text.
    heard: Option<Instant>,
    told: Option<(Instant, [f32; 31])>,
}
/// The captions that a film brings itself, with their names.
fn embedded(m: &Playback) -> Vec<(String, Vec<Cue>)> {
    let name = |i: usize| m.source.languages.get(i).map_or("", String::as_str);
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
#[cfg(test)]
fn pace(start: Instant) {
    std::thread::sleep(Duration::from_millis(16).saturating_sub(start.elapsed()))
}

#[cfg(test)]
mod soak;
