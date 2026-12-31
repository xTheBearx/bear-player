//! Share rendering state, geometry and text measurements between desktop views.

use super::*;
use look::{Icon, Theme};
mod controls;
pub(super) use controls::thumb_rect;
mod deep;
mod defaults;
mod dialog;
#[cfg(any(windows, target_os = "linux"))]
mod direct;
pub(super) mod feedback;
mod field;
mod flyout;
mod guide;
mod menus;
mod navigator;
mod panel;
mod preferences_dialog;
mod present;
mod preview;
mod queue;
mod reference;
#[cfg(test)]
pub(super) mod seek;
mod stage;
mod start;
mod still;
mod style;
mod tabs;
pub(super) mod tooltip;
mod transitions;
pub(super) use present::present;
use stage::stage;
/// Size of ordinary text.
const TEXT: f32 = look::tokens::BODY;
/// Menus over the picture and their titles.
pub(super) const TITLES: [(super::Menu, &str); 8] = [
    (super::Menu::Files, "File"),
    (super::Menu::View, "View"),
    (super::Menu::Play, "Playback"),
    (super::Menu::Audio, "Audio"),
    (super::Menu::Subtitles, "Captions"),
    (super::Menu::Video, "Video"),
    (super::Menu::Recent, "Recent"),
    (super::Menu::Help, "Help"),
];
/// Shown at the right end of the status bar.
pub(super) const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));

pub(super) fn dialog_name(menu: Menu) -> Option<&'static str> {
    use Menu::*;
    Some(match menu {
        Network => "Network address",
        Unsaved => "Confirm changes",
        Playlist => "Open playlist",
        Servers => "Media servers",
        Find => "Find caption text",
        Align => "Sync a caption",
        Photograph => "Image information",
        Decoder(_) => "Hardware decoding",
        _ => return other_dialog(menu),
    })
}

fn other_dialog(menu: Menu) -> Option<&'static str> {
    use Menu::*;
    Some(match menu {
        About => "About Bear Player",
        Guide => "How to use Bear Player",
        Diagnostics => "Diagnostics",
        Updates => "Updates",
        Hevc(_) => "Repair",
        Name => "Save playlist",
        Bookmark => "Bookmark this position",
        Saved => "Saved playlists",
        Marks => "Bookmarks",
        _ => return None,
    })
}

pub(super) fn modal(menu: Menu) -> bool {
    use Menu::{Defaults, Preferences, Sound, Style};
    let editor = matches!(menu, Preferences(_) | Style | Sound | Defaults);
    editor || dialog_name(menu).is_some()
}

fn dismiss_action(menu: Menu) -> Action {
    match menu {
        Menu::Decoder(id) => Action::CancelDecoder(id),
        _ => Action::Hide,
    }
}

#[test]
fn clicking_outside_the_decoder_prompt_cancels_that_request() {
    let outside = dismiss_action(Menu::Decoder(17));
    assert!(matches!(outside, Action::CancelDecoder(17)));
    assert!(matches!(dismiss_action(Menu::Video), Action::Hide));
}

/// The title that a menu belongs to.
pub(super) fn home(menu: super::Menu) -> super::Menu {
    use super::Menu::*;
    match menu {
        Main | Disc | Video => menu,
        Network | Playlist | Servers | Files | Hevc(_) => Files,
        Help | Guide | Updates | About => Help,
        Diagnostics | View | Color | Size | Preferences(_) => View,
        Photograph | Decoder(_) => Video,
        Chapters | Play | Repeat => Play,
        Audio | Sound | Devices => Audio,
        Subtitles | Style | Secondary | Find | Align => Subtitles,
        Recent | Continue => Recent,
        _ => Library,
    }
}
fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect::new(x, y, w.max(1) as u32, h.max(1) as u32)
}
pub(super) struct Surface<'a> {
    creator: &'a sdl2::render::TextureCreator<sdl2::video::WindowContext>,
    cached: Option<(
        usize,
        usize,
        Option<bear_player::Basic>,
        sdl2::render::Texture<'a>,
    )>,
    uploaded: Option<(u64, usize, Option<bear_player::Planes>)>,
    /// File and place of the last picture, and whether a program drew it.
    last: Option<(std::path::PathBuf, Rect, picture::Place, bool)>,
    /// The program for colours that SDL cannot convert.
    program: Option<card::Card>,
    failed: bool,
    deep_failed: bool,
    disc: Option<(u64, Option<usize>, sdl2::render::Texture<'a>)>,
    second: Option<reference::Side<'a>>,
    repair: Option<preview::Pair<'a>>,
    transition: transitions::Blend<'a>,
    detail: Option<navigator::Texture<'a>>,
}
impl Desktop {
    pub(super) fn detect_renderer(&mut self, c: &WindowCanvas) {
        self.card = capable(c);
        #[cfg(windows)]
        {
            self.d3d11 = c.info().name == "direct3d11";
        }
    }
}

/// The colours that the graphics card can convert.
pub(super) fn capable(c: &WindowCanvas) -> bear_player::Card {
    let info = c.info();
    if info.name == "software" || !info.texture_formats.contains(&PixelFormatEnum::IYUV) {
        bear_player::Card::Nothing
    } else if card::Card::likely(c) {
        bear_player::Card::Any
    } else {
        bear_player::Card::Fixed
    }
}
/// Tell SDL how the colours of planes are stored. OpenGL looks at it when a
/// texture is made, and others when it is drawn.
#[allow(unsafe_code)]
pub(super) fn colours(planes: bear_player::Basic) {
    use sdl2::sys::{SDL_SetYUVConversionMode, SDL_YUV_CONVERSION_MODE::*};
    let mode = match planes {
        bear_player::Basic::Standard => SDL_YUV_CONVERSION_BT601,
        bear_player::Basic::High => SDL_YUV_CONVERSION_BT709,
        bear_player::Basic::Full => SDL_YUV_CONVERSION_JPEG,
    };
    // SAFETY: this only stores the value. Drawing is on this thread as well.
    unsafe { SDL_SetYUVConversionMode(mode) }
}
impl<'a> Surface<'a> {
    fn remember(
        &mut self,
        file: &std::path::Path,
        area: Rect,
        place: picture::Place,
        program: bool,
    ) {
        // Only reuse the path. The renderer and transform can change without
        // a resize, leaving the opening frame in the other renderer's texture.
        let path = match self.last.take() {
            Some((path, ..)) if path == file => path,
            _ => file.to_owned(),
        };
        self.last = Some((path, area, place, program));
    }

    pub(super) fn new(
        creator: &'a sdl2::render::TextureCreator<sdl2::video::WindowContext>,
    ) -> Self {
        Self {
            creator,
            cached: None,
            uploaded: None,
            last: None,
            program: None,
            failed: false,
            deep_failed: false,
            disc: None,
            second: None,
            repair: None,
            transition: Default::default(),
            detail: None,
        }
    }
}
fn measure(f: &Font, s: &str, px: f32) -> i32 {
    zoom::width(f, s.chars().take(300), px)
}
/// Break a text into lines of a limited width, between words if possible.
fn wrap(f: &Font, s: &str, px: f32, width: i32) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut used = 0;
    for word in s.split_inclusive(' ').take(2000) {
        let n = zoom::width(f, word.chars(), px);
        if used > 0 && used + n > width {
            lines.push(String::new());
            used = 0
        }
        for ch in word.chars() {
            let n = zoom::width(f, std::iter::once(ch), px);
            if used + n > width {
                lines.push(String::new());
                used = 0
            }
            lines.last_mut().unwrap().push(ch);
            used += n
        }
    }
    lines
}

fn playback_diagnostics(p: &Player, m: &Playback) -> String {
    format!(
        "{:.1} ms decode   {} frames   {:.1} MiB ready   \
             {} stalls   {} skipped   {} recovered   {:.0} ms queued   {}",
        m.stats.decode_ms,
        m.buffered(),
        m.bytes() as f64 / 1048576.,
        m.stats.stalls,
        m.stats.dropped,
        m.stats.recovered,
        p.queued() as f64 * 1000. / p.audio.spec().freq as f64,
        if let Some(i) = m.output.shown
            && m.source.audio
        {
            format!(
                "A−V {:+.1} ms",
                1000.
                    * (p.head
                        - p.speed * p.queued() as f64 / p.audio.spec().freq as f64
                        - m.timeline.start(i, m.source.fps))
            )
        } else {
            String::new()
        }
    )
}
/// What the player is doing, or what it has to say.
pub(super) fn status(p: &Player) -> String {
    if p.loader.busy() {
        "Opening media…".into()
    } else if p.diagnostics
        && let Some(m) = &p.media
    {
        playback_diagnostics(p, m)
    } else if p.media.as_ref().is_some_and(|m| m.waiting) {
        "Buffering…".into()
    } else if !p.msg.is_empty() {
        p.msg.clone()
    } else if let Some(notice) = p.media.as_ref().and_then(|m| m.source.notice.as_ref()) {
        notice.clone()
    } else {
        playback_label(p).into()
    }
}
fn playback_label(p: &Player) -> &'static str {
    if p.media.is_none() {
        "Ctrl+O opens files, Ctrl+D a folder"
    } else if p.playing && p.audio.silent() && p.media.as_ref().is_some_and(|m| m.source.audio) {
        "Playing without sound · no sound device found"
    } else if p.playing {
        "Playing"
    } else {
        "Paused"
    }
}
/// Whether the status is a message and no plain state.
fn notable(p: &Player) -> bool {
    !p.msg.is_empty() || p.media.as_ref().is_some_and(|m| m.source.notice.is_some())
}
/// Controls over a picture that fills the screen.
/// Where the volume shows on a full screen, if it was changed just now.
fn volume_plate(w: i32, p: &Player) -> Option<Rect> {
    if p.is_still() {
        return None;
    }
    let recent = |t: Instant| t.elapsed() < Duration::from_millis(1500);
    let shown = p.ui.full && p.ui.pip.is_none() && p.ui.loud.is_some_and(recent);
    // An open panel keeps its place.
    let right = if p.ui.over.is_some() { 348 } else { 16 };
    shown.then(|| rect(w - right - 256, 16, 256, 40))
}
fn floating_bar(w: i32, h: i32) -> Rect {
    let width = (w * 2 / 5).clamp(700, 960).min(w - 32);
    rect((w - width) / 2, h - 24 - 88, width, 88)
}
fn time(p: &Player) -> (String, String) {
    let end = match &p.media {
        Some(m) if m.source.live => "LIVE".into(),
        Some(m) => duration(m.duration()),
        None => return ("—".into(), "—".into()),
    };
    (clock(p.pos), end)
}
fn duration(seconds: f64) -> String {
    if seconds.is_finite() && seconds > 0. {
        clock(seconds)
    } else {
        "—".into()
    }
}

#[test]
fn unknown_duration_does_not_look_like_the_position_at_zero() {
    assert_eq!(duration(f64::NAN), "—");
    assert_eq!(duration(0.), "—");
    assert_ne!(duration(0.), clock(0.));
    assert_eq!(duration(5.), clock(5.));
}

struct Bar<'a> {
    labels: access::Labels,
    c: &'a mut WindowCanvas,
    f: &'a Font,
    buttons: Vec<(Rect, Action)>,
    /// Glass that stands on the picture.
    covers: Vec<Rect>,
    /// The title row of the queue.
    head: Option<Rect>,
    /// The first file that the queue shows, within the length of the list.
    offset: usize,
    mouse: (i32, i32),
    theme: Theme,
}
#[cfg(test)]
pub(super) fn draw(c: &mut WindowCanvas, f: &Font, p: &mut Player) -> Result<(), String> {
    let creator = c.texture_creator();
    present(&mut Surface::new(&creator), c, f, p)
}
