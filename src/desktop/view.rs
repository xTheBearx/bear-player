use super::*;
use look::{Icon, Theme};
mod panel;
mod queue;
/// Size of ordinary text.
const TEXT: f32 = 12.;
/// Menus over the picture and their titles.
pub(super) const TITLES: [(super::Menu, &str); 7] = [
    (super::Menu::Files, "File"),
    (super::Menu::View, "View"),
    (super::Menu::Play, "Playback"),
    (super::Menu::Audio, "Audio"),
    (super::Menu::Subtitles, "Captions"),
    (super::Menu::Video, "Video"),
    (super::Menu::Recent, "Recent"),
];
/// Shown at the right end of the status bar.
pub(super) const VERSION: &str = concat!("Version ", env!("CARGO_PKG_VERSION"));
pub(super) const DECODE_UNAVAILABLE: &str = "Hardware decoding requires --compatibility";

fn decode_option(isolated: bool, requested: bool) -> (String, Action, bool) {
    if isolated {
        (DECODE_UNAVAILABLE.into(), Action::Keep, false)
    } else {
        (
            "Decode on the graphics card".into(),
            Action::Decode,
            requested,
        )
    }
}

#[test]
fn isolated_playback_disables_only_the_decode_option() {
    for requested in [false, true] {
        let (text, action, checked) = decode_option(true, requested);
        assert!(text.contains("--compatibility"));
        assert!(matches!(action, Action::Keep));
        assert!(!checked);
        let (_, action, checked) = decode_option(false, requested);
        assert!(matches!(action, Action::Decode));
        assert_eq!(checked, requested);
    }
}

/// The title that a menu belongs to.
pub(super) fn home(menu: super::Menu) -> super::Menu {
    use super::Menu as M;
    match menu {
        M::Main => M::Main,
        M::Disc => M::Disc,
        M::Network | M::Playlist | M::Servers | M::Updates | M::Files => M::Files,
        M::View | M::Color | M::Size => M::View,
        M::Chapters | M::Play => M::Play,
        M::Audio | M::Sound | M::Devices => M::Audio,
        M::Subtitles | M::Style | M::Secondary | M::Find | M::Align => M::Subtitles,
        M::Video => M::Video,
        M::Recent | M::Continue => M::Recent,
        _ => M::Library,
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
    disc: Option<(u64, Option<usize>, sdl2::render::Texture<'a>)>,
    second: Option<sdl2::render::Texture<'a>>,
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
            disc: None,
            second: None,
        }
    }
}
fn stage(
    surface: &mut Surface,
    c: &mut WindowCanvas,
    f: &Font,
    p: &Player,
    w: i32,
    h: i32,
    lift: i32,
    theme: Theme,
) -> Result<(), String> {
    let accent = theme.accent;
    let inside = c.viewport().size();
    let inside = (inside.0 as i32, inside.1 as i32);
    if let Some(m) = &p.media {
        if m.frames.is_empty() && m.video {
            // Keep the picture until the one at the new position is ready.
            if let Some((path, area, place, program)) = &surface.last
                && p.list.get(p.idx) == Some(path)
                && area.right() <= inside.0
                && area.bottom() <= inside.1
            {
                match (&surface.cached, &surface.program) {
                    (_, Some(card)) if *program => card.draw(c, *place, *area)?,
                    (Some((_, _, _, tex)), _) if !program => place.draw(c, tex, *area)?,
                    _ => (),
                }
            }
        } else if m.frames.is_empty() {
            fill(c, rect(0, 0, w, h), theme.window);
            if h < 210 {
                label(
                    c,
                    f,
                    &filename(&p.list[p.idx]),
                    24,
                    h / 2,
                    19.,
                    theme.ink,
                    w - 48,
                )
            } else {
                let mut left = 32;
                if let Some(art) = &m.art {
                    let creator = c.texture_creator();
                    let size = (h / 3).min(w / 3).min(220);
                    if let Ok(mut tex) = creator.create_texture_streaming(
                        PixelFormatEnum::RGB24,
                        art.w as u32,
                        art.h as u32,
                    ) {
                        let scale = size as f64 / art.w.max(art.h) as f64;
                        if upload(&mut tex, &art.data, art.w * 3).is_ok() {
                            let place = rect(
                                24,
                                h / 3 - size / 2,
                                (art.w as f64 * scale) as i32,
                                (art.h as f64 * scale) as i32,
                            );
                            let _ = c.copy(&tex, None, zoom::area(place));
                            left += size + 12;
                        }
                    }
                }
                label(
                    c,
                    f,
                    "NOW PLAYING",
                    left,
                    h / 3 - 34,
                    13.,
                    theme.muted,
                    w - left - 28,
                );
                label(
                    c,
                    f,
                    &p.list[p.idx]
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy(),
                    left,
                    h / 3,
                    26.,
                    theme.ink,
                    w - left - 28,
                );
                label(
                    c,
                    f,
                    &p.loader
                        .details()
                        .map_or_else(|| format!("{} Hz", m.rate), |d| d.summary.join("  ·  ")),
                    left,
                    h / 3 + 33,
                    14.,
                    theme.muted,
                    w - left - 28,
                );
                if p.sound.spectrum {
                    let width = (w - 64) / 31;
                    for (i, &v) in p.sound.bars.iter().enumerate() {
                        let height = (v * h as f32 * 0.32) as i32;
                        fill(
                            c,
                            rect(32 + i as i32 * width, h * 4 / 5 - height, width - 3, height),
                            accent,
                        );
                    }
                } else {
                    for i in 0..(w - 64) / 5 {
                        let n = i as usize * 5 * m.samples.len() / (w - 64) as usize;
                        let v = m.samples[n..]
                            .iter()
                            .take(128)
                            .map(|x| x[0].abs())
                            .fold(0., f32::max)
                            .min(1.);
                        let a = (v * 55.) as i32;
                        fill(
                            c,
                            Rect::new(32 + 5 * i, h * 3 / 5 - a, 3, (2 * a + 2) as u32),
                            if (n + m.origin()) as f64 / m.rate as f64 <= p.pos {
                                accent
                            } else {
                                theme.faint
                            },
                        )
                    }
                }
            }
        } else {
            let (full, units) = (w, h);
            let reference = p.ui.compare.reference.as_ref();
            let half = if reference.is_some() { w / 2 } else { w };
            // The picture takes every pixel of the screen, whatever the size
            // of the interface.
            let (w, h) = if reference.is_some() {
                (zoom::at(half), inside.1)
            } else {
                inside
            };
            let (data, width, height, ratio) =
                p.ui.picture
                    .image(p.ui.adaptive.pixels(&m.frames[0]), m.w, m.h);
            let a = w.min((h as f64 * ratio).round() as i32).max(1);
            let b = h.min((w as f64 / ratio).round() as i32).max(1);
            let place = p.ui.picture.place(m.w, m.h);
            // Software renderers otherwise convert the entire source texture
            // before shrinking it to the viewport. Sample only visible pixels.
            let (source_w, source_h) = (width, height);
            let shrink =
                width > 2 * a as usize && height > 2 * b as usize && c.info().name == "software";
            let (width, height) = if shrink {
                (a as usize, b as usize)
            } else {
                (width, height)
            };
            let area = Rect::new((w - a) / 2, (h - b) / 2, a as u32, b as u32);
            let key = (p.ui.generation, m.shown.unwrap_or_default(), m.planes);
            let program = m.planes.filter(|p| p.basic().is_none());
            if let Some(planes) = program {
                // The processor takes over if the card does not do it.
                let mut show = || {
                    if surface.program.as_ref().is_some_and(|p| p.lost(c)) {
                        surface.program = None;
                        surface.uploaded = None
                    }
                    if surface.program.is_none() {
                        surface.program = Some(card::Card::new(c)?)
                    }
                    let card = surface.program.as_mut().unwrap();
                    if surface.uploaded != Some(key) {
                        card.load(c, data, planes, (width, height))?;
                        surface.uploaded = Some(key)
                    }
                    card.draw(c, place, area)
                };
                if let Err(e) = show() {
                    eprintln!("{e}");
                    surface.failed = true;
                    surface.uploaded = None
                }
            } else {
                let basic = m.planes.and_then(|p| p.basic());
                let format = if basic.is_some() {
                    PixelFormatEnum::IYUV
                } else {
                    PixelFormatEnum::RGB24
                };
                if let Some(planes) = basic {
                    colours(planes)
                }
                if surface
                    .cached
                    .as_ref()
                    .is_none_or(|(w, h, f, _)| (*w, *h, *f) != (width, height, basic))
                {
                    let mut tex = surface
                        .creator
                        .create_texture_streaming(format, width as u32, height as u32)
                        .map_err(|e| e.to_string())?;
                    if p.ui.card != bear_player::Card::Nothing {
                        tex.set_scale_mode(sdl2::render::ScaleMode::Linear)
                    }
                    surface.cached = Some((width, height, basic, tex));
                    surface.uploaded = None;
                }
                let tex = &mut surface.cached.as_mut().unwrap().3;
                if surface.uploaded != Some(key) {
                    if basic.is_some() {
                        let half = width.div_ceil(2);
                        let (y, rest) = data.split_at(width * height);
                        let size = half * height.div_ceil(2);
                        let (u, v) = (&rest[..size], &rest[size..2 * size]);
                        tex.update_yuv(None, y, width, u, half, v, half)
                            .map_err(|e| e.to_string())?
                    } else if shrink {
                        tex.with_lock(None, |bytes, pitch| {
                            let columns: Vec<_> = (0..width)
                                .map(|x| 3 * ((2 * x + 1) * source_w / (2 * width)))
                                .collect();
                            for y in 0..height {
                                let base = 3 * source_w * ((2 * y + 1) * source_h / (2 * height));
                                let row = &data[base..base + 3 * source_w];
                                for (pixel, &offset) in bytes[y * pitch..][..width * 3]
                                    .chunks_exact_mut(3)
                                    .zip(&columns)
                                {
                                    pixel.copy_from_slice(&row[offset..offset + 3]);
                                }
                            }
                        })?;
                    } else {
                        upload(tex, data, width * 3)?;
                    }
                    surface.uploaded = Some(key);
                }
                place.draw(c, tex, area)?;
            }
            if surface
                .last
                .as_ref()
                .is_none_or(|l| l.1 != area || l.0 != p.list[p.idx])
            {
                surface.last = Some((p.list[p.idx].clone(), area, place, program.is_some()))
            }
            inspect(c, f, p, m, zoom::units(area));
            if let Some(r) = reference {
                fill(c, rect(half - 1, 0, 2, units), GRAY);
                if p.ui.compare.ready
                    && let Some(pixels) = r.frames.first()
                {
                    let scale = (w as f64 / r.w as f64).min(h as f64 / r.h as f64);
                    let rw = (r.w as f64 * scale).round().max(1.) as i32;
                    let rh = (r.h as f64 * scale).round().max(1.) as i32;
                    if surface.second.as_ref().is_none_or(|t| {
                        let q = t.query();
                        q.width != r.w as u32 || q.height != r.h as u32
                    }) {
                        surface.second = Some(
                            surface
                                .creator
                                .create_texture_streaming(
                                    PixelFormatEnum::RGB24,
                                    r.w as u32,
                                    r.h as u32,
                                )
                                .map_err(|e| e.to_string())?,
                        );
                    }
                    let tex = surface.second.as_mut().unwrap();
                    upload(tex, pixels, r.w * 3)?;
                    c.copy(
                        &*tex,
                        None,
                        rect(w + (inside.0 - w - rw) / 2, (h - rh) / 2, rw, rh),
                    )?;
                }
                for (x, title, i) in [
                    (0, filename(&p.list[p.idx]), m.shown),
                    (half, p.ui.compare.title.clone(), r.shown),
                ] {
                    fill(c, rect(x, 0, half, 25), PANEL);
                    label(
                        c,
                        f,
                        &format!("#{}  {}", i.unwrap_or(0), title),
                        x + 8,
                        4,
                        14.,
                        WHITE,
                        half - 16,
                    )
                }
            } else {
                surface.second = None
            }
        }
        if p.cc {
            // Controls over the picture push the captions up.
            captions::draw(p, c, f, w, h, lift);
        }
    } else {
        fill(c, rect(0, 0, w, h), theme.window);
        let mut center = |text: &str, y: i32, px: f32, color: Color| {
            let n = measure(f, text, px).min(w - 24);
            label(c, f, text, (w - n) / 2, y, px, color, n + 4)
        };
        let name = p.list.get(p.idx).map(|v| filename(v));
        match name {
            Some(name) if !p.msg.is_empty() => {
                center(&name, h / 2 - 8, 18., theme.ink);
                center(&p.msg, h / 2 + 18, 13., theme.warn)
            }
            Some(name) => center(&name, h / 2 - 8, 18., theme.ink),
            None => {
                center("Drop media here", h / 2 - 8, 22., theme.ink);
                let hint = "Files, folders, playlists or subtitles";
                center(hint, h / 2 + 18, 13., theme.muted)
            }
        }
    }
    Ok(())
}
/// Width of a text in units.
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
/// What the player is doing, or what it has to say.
fn status(p: &Player) -> String {
    if p.loader.busy() {
        "Opening media…".into()
    } else if p.diagnostics
        && let Some(m) = &p.media
    {
        format!(
            "{:.1} ms decode   {} frames   {:.1} MiB ready   {} stalls   {} skipped   {} recovered   {:.0} ms queued   {}",
            m.decode_ms,
            m.buffered(),
            m.bytes() as f64 / 1048576.,
            m.stalls,
            m.dropped,
            m.recovered,
            p.queued() as f64 * 1000. / p.audio.spec().freq as f64,
            if let Some(i) = m.shown
                && m.audio
            {
                format!(
                    "A−V {:+.1} ms",
                    1000.
                        * (p.head
                            - p.speed * p.queued() as f64 / p.audio.spec().freq as f64
                            - m.timeline.start(i, m.fps))
                )
            } else {
                String::new()
            }
        )
    } else if p.media.as_ref().is_some_and(|m| m.waiting) {
        "Buffering…".into()
    } else if !p.msg.is_empty() {
        p.msg.clone()
    } else if let Some(notice) = p.media.as_ref().and_then(|m| m.notice.as_ref()) {
        notice.clone()
    } else if p.media.is_none() {
        "Ctrl+O opens files, Ctrl+D a folder".into()
    } else if p.playing && p.audio.silent() && p.media.as_ref().is_some_and(|m| m.audio) {
        "Playing without sound · no sound device found".into()
    } else if p.playing {
        "Playing".into()
    } else {
        "Paused".into()
    }
}
/// Whether the status is a message and no plain state.
fn notable(p: &Player) -> bool {
    !p.msg.is_empty() || p.media.as_ref().is_some_and(|m| m.notice.is_some())
}
/// Controls over a picture that fills the screen.
/// Where the volume shows on a full screen, if it was changed just now.
fn volume_plate(w: i32, p: &Player) -> Option<Rect> {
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
        Some(m) if m.live => "LIVE".into(),
        Some(m) => clock(m.duration()),
        None => clock(0.),
    };
    (clock(p.pos), end)
}
struct Bar<'a> {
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
/// Height of a row in a menu.
fn tall(row: &(String, Action, bool), first: bool) -> i32 {
    match row.1 {
        Action::Keep if row.0.is_empty() => 9,
        Action::Keep if first => 24,
        Action::Keep => 31,
        Action::Slide(_) => 28,
        _ => 26,
    }
}
impl Bar<'_> {
    /// A menu with these rows at a place of a given width. Returns its area.
    fn sheet(
        &mut self,
        (x, y, width): (i32, i32, i32),
        items: &[(String, Action, bool)],
        top: bool,
        p: &Player,
    ) -> Rect {
        let theme = self.theme;
        let heights = items
            .iter()
            .enumerate()
            .map(|(i, row)| tall(row, top && i == 0));
        let heights = heights.collect::<Vec<_>>();
        let area = rect(x, y, width, heights.iter().sum::<i32>() + 8);
        fill(self.c, area, theme.panel);
        look::frame(self.c, area, theme.outline);
        self.buttons.push((area, Action::Keep));
        let mut y = y + 4;
        for ((name, a, active), h) in items.iter().zip(heights) {
            let r = rect(x + 1, y, width - 2, h);
            match *a {
                Action::Keep => {
                    if h != 24 {
                        let (a, b) = ((x + 1, y + 4), (r.right() - 1, y + 4));
                        look::line(self.c, a, b, theme.edge)
                    }
                    let width = width - 40;
                    label(
                        self.c,
                        self.f,
                        name,
                        x + 27,
                        y + h - 7,
                        11.,
                        theme.muted,
                        width,
                    )
                }
                Action::Slide(dial) => self.dial(rect(x + 27, y, width - 40, h), name, 82, dial, p),
                Action::Tab(Some(i)) => {
                    let left = rect(r.x(), y, width - 34, h);
                    self.entry(left, name, *a, *active);
                    self.cross(rect(left.right(), y, 32, h), Action::CloseTab(i))
                }
                a => {
                    if matches!(a, Action::Beside(s) if p.ui.beside.open == Some(s)) {
                        fill(self.c, r, theme.selection)
                    }
                    self.entry(r, name, a, *active)
                }
            }
            y += h
        }
        area
    }
    fn defaults(&mut self, w: i32, h: i32, picker: &associations::Picker) {
        let x = (w - 800) / 2;
        let y = (h - 444) / 2;
        self.buttons.push((rect(0, 0, w, h), Action::Hide));
        fill(self.c, rect(0, 0, w, h), Color::RGBA(0, 0, 0, 160));
        fill(self.c, rect(x, y, 800, 444), self.theme.panel);
        label(
            self.c,
            self.f,
            "Open with Bear Player",
            x + 22,
            y + 34,
            21.,
            self.theme.ink,
            748,
        );
        let hint = if cfg!(windows) {
            "Select extensions, then confirm each default in Windows Settings."
        } else {
            "Select file types to change. Extensions sharing a MIME type change together."
        };
        label(
            self.c,
            self.f,
            hint,
            x + 22,
            y + 60,
            15.,
            self.theme.muted,
            750,
        );
        for (i, name) in associations::GROUPS.iter().enumerate() {
            self.button(
                rect(x + 22 + i as i32 * 190, y + 77, 184, 32),
                name,
                Action::Group(i),
                picker.group == i,
            )
        }
        let types = || {
            let all = associations::TYPES.iter().enumerate();
            all.filter(|(_, t)| t.group == picker.group)
        };
        // Six comfortable rows, or eight narrow ones.
        let count = types().count();
        let pitch = if count > 24 { 30 } else { 37 };
        let columns = count.div_ceil(8).max(4);
        let width = 760 / columns as i32;
        for (j, (i, item)) in types().enumerate() {
            let selected = picker.selected.contains(&i);
            let text = format!(
                "{}  {}",
                if selected { "[x]" } else { "[ ]" },
                item.extensions
            );
            self.button(
                rect(
                    x + 22 + (j % columns) as i32 * width,
                    y + 122 + (j / columns) as i32 * pitch,
                    width - 6,
                    pitch - 4,
                ),
                &text,
                Action::FileType(i),
                selected,
            );
        }
        label(
            self.c,
            self.f,
            "Only selected types are applied. Other defaults stay unchanged.",
            x + 22,
            y + 365,
            14.,
            self.theme.muted,
            750,
        );
        self.button(
            rect(x + 22, y + 386, 128, 36),
            "Cancel",
            Action::Hide,
            false,
        );
        self.button(
            rect(x + 160, y + 386, 144, 36),
            "Clear selection",
            Action::ResetSelection,
            false,
        );
        let enabled = !picker.selected.is_empty() && !picker.busy();
        let verb = if picker.busy() {
            "Working…"
        } else if cfg!(windows) {
            "Open Windows Settings"
        } else {
            "Apply selected"
        };
        self.button(
            rect(x + 516, y + 386, 260, 36),
            &format!("{verb}  ({})", picker.selected.len()),
            if enabled {
                Action::ApplyDefaults
            } else {
                Action::ResetSelection
            },
            enabled,
        )
    }
    fn button(&mut self, r: Rect, s: &str, a: Action, active: bool) {
        let theme = self.theme;
        theme.button(self.c, r, active, r.contains_point(self.mouse));
        let fg = if active { theme.on_chip } else { theme.ink };
        let width = r.width() as i32;
        let n = measure(self.f, s, TEXT);
        let inset = if width > 160 && n < width - 24 {
            10
        } else {
            ((width - n) / 2).max(5)
        };
        let y = r.center().y + 4;
        label(
            self.c,
            self.f,
            s,
            r.x() + inset,
            y,
            TEXT,
            fg,
            width - inset - 4,
        );
        self.buttons.push((r, a))
    }
    /// A tab with a line under the chosen one. Returns its width.
    fn tab(&mut self, x: i32, y: i32, icon: Icon, s: &str, a: Action, active: bool) -> i32 {
        let theme = self.theme;
        let r = rect(x, y, measure(self.f, s, TEXT) + 40, 27);
        if active || r.contains_point(self.mouse) {
            fill(self.c, r, theme.hover)
        }
        if active {
            fill(
                self.c,
                rect(x, r.bottom() - 2, r.width() as i32, 2),
                theme.accent,
            )
        }
        let color = if active { theme.ink } else { theme.muted };
        theme.icon(self.c, icon, x + 17, y + 13, color);
        label(
            self.c,
            self.f,
            s,
            x + 31,
            y + 18,
            TEXT,
            color,
            r.width() as i32 - 31,
        );
        self.buttons.push((r, a));
        r.width() as i32
    }
    /// A button without a frame until the mouse is over it.
    fn flat(&mut self, r: Rect, icon: Icon, a: Action, active: bool) {
        let theme = self.theme;
        if active {
            fill(self.c, r, theme.chip)
        } else if r.contains_point(self.mouse) {
            fill(self.c, r, theme.hover)
        }
        let color = if active { theme.on_chip } else { theme.ink };
        theme.icon(self.c, icon, r.center().x, r.center().y, color);
        self.buttons.push((r, a))
    }
    /// The seek bar with missing parts, chapters and loop marks. The track is
    /// given by its left end, its width and the top of the area to click.
    fn position(&mut self, (left, width, top): (i32, i32, i32), p: &Player) {
        let theme = self.theme;
        let y = top + 15;
        let duration = p.media.as_ref().map_or(0., Playback::duration);
        let place = |t: f64| {
            let part = if duration > 0. { t / duration } else { 0. };
            left + (width as f64 * part.clamp(0., 1.)) as i32
        };
        let x = place(p.pos);
        fill(self.c, rect(left, y - 1, width, 3), theme.outline);
        if x > left {
            fill(self.c, rect(left, y - 1, x - left, 3), theme.accent)
        }
        if duration > 0.
            && let Some(m) = &p.media
        {
            // Parts of the file that are not there.
            for &(a, z) in &m.missing {
                let (a, z) = (place(a), place(z).max(place(a) + 2));
                fill(self.c, rect(a, y - 4, z - a, 9), theme.chrome);
                for x in (a..z).step_by(4) {
                    fill(self.c, rect(x, y - 3, 2.min(z - x), 7), theme.warn)
                }
            }
            for (t, _) in &m.chapters {
                fill(self.c, rect(place(*t) - 1, y - 5, 2, 11), theme.muted)
            }
            for t in p.marks.into_iter().flatten() {
                fill(self.c, rect(place(t) - 1, y - 8, 3, 17), theme.ink)
            }
        }
        theme.thumb(self.c, x, y, 6);
        self.buttons
            .push((rect(left - 8, top, width + 16, 28), Action::Seek))
    }
    /// A line that is full at the loudest volume, with a mark at 100 %.
    /// Returns where the volume is on it.
    fn loudness(&mut self, x: i32, y: i32, width: i32, thick: u32, p: &Player) -> i32 {
        let theme = self.theme;
        let top = y - thick as i32 / 2;
        let place = |v: f32| x + (width as f32 * v / LOUDEST).round() as i32;
        let (whole, end) = (place(1.), place(p.volume));
        let mut part = |from: i32, to: i32, color| {
            if to > from {
                fill(self.c, rect(from, top, to - from, thick as i32), color)
            }
        };
        part(x, x + width, theme.outline);
        part(x, end.min(whole), theme.accent);
        // More than is in the file.
        part(whole, end, theme.warn);
        fill(
            self.c,
            rect(whole, top - 3, 1, thick as i32 + 6),
            theme.muted,
        );
        end
    }
    /// The volume in the corner of a full screen, for a while after a change.
    fn changed_volume(&mut self, w: i32, p: &Player) {
        let Some(r) = volume_plate(w, p) else { return };
        look::glass(self.c, r);
        let (theme, y) = (self.theme, r.center().y);
        let icon = if p.volume == 0. || p.audio.silent() {
            Icon::Muted
        } else {
            Icon::Volume
        };
        theme.icon(self.c, icon, r.x() + 21, y, theme.ink);
        self.loudness(r.x() + 44, y, 140, 4, p);
        let text = if p.volume == 0. {
            "Muted".into()
        } else {
            format!("{:.0}%", p.volume * 100.)
        };
        let n = measure(self.f, &text, 14.);
        let x = r.right() - 16 - n;
        label(self.c, self.f, &text, x, y + 5, 14., theme.ink, n + 4)
    }
    fn volume(&mut self, x: i32, y: i32, width: i32, p: &Player) {
        let theme = self.theme;
        let icon = if p.volume == 0. || p.audio.silent() {
            Icon::Muted
        } else {
            Icon::Volume
        };
        self.flat(rect(x, y - 16, 32, 32), icon, Action::Key(K::M), false);
        let x = x + 38;
        let end = self.loudness(x, y, width, 3, p);
        theme.thumb(self.c, end, y, 5);
        self.buttons
            .push((rect(x - 4, y - 14, width + 8, 28), Action::Volume))
    }
    fn captions(&mut self, r: Rect, p: &Player) {
        let theme = self.theme;
        let active = p.cc && !p.cues.is_empty();
        if active {
            fill(self.c, r, theme.chip)
        } else if r.contains_point(self.mouse) {
            fill(self.c, r, theme.hover)
        }
        let color = if active { theme.on_chip } else { theme.ink };
        let n = measure(self.f, "CC", TEXT);
        let x = r.center().x - n / 2;
        label(
            self.c,
            self.f,
            "CC",
            x,
            r.center().y + 4,
            TEXT,
            color,
            n + 2,
        );
        self.buttons.push((r, Action::Key(K::C)))
    }
    fn glass(&mut self, r: Rect) {
        look::glass(self.c, r);
        self.covers.push(r)
    }
    /// Title, panel and controls over a picture that fills the screen.
    /// Returns the scroll position of the details.
    fn floating(&mut self, w: i32, h: i32, p: &Player) -> usize {
        let (theme, ui) = (self.theme, &p.ui);
        let bar = floating_bar(w, h);
        let mut scroll = ui.scroll;
        // The panel ends above the controls.
        if let Some(facts) = ui.over {
            let room = bar.y() - 32;
            let rows = p.list.iter().filter(|p| ui.lib.accepts(p)).count() as i32;
            let height = if facts {
                560
            } else {
                queue::height(rows.clamp(3, 40))
            };
            let r = rect(w - 336, 16, 320, height.min(room));
            self.glass(r);
            if facts {
                scroll = self.details(r.x(), r.y(), 320, r.height() as i32, p)
            } else {
                self.queue(r.x(), r.y(), 319, r.bottom() - 6, p)
            }
        }
        let title = p
            .list
            .get(p.idx)
            .map_or("Bear Player".into(), |v| filename(v));
        let count = format!("{} of {}", p.idx + 1, p.list.len());
        let count = if p.list.len() > 1 { count.as_str() } else { "" };
        let more = measure(self.f, count, TEXT);
        let taken = if ui.over.is_some() { 336 } else { 0 };
        let taken = volume_plate(w, p).map_or(taken, |r| w - r.x());
        let room = w - 32 - 44 - 28 - more - taken;
        let n = measure(self.f, &title, 13.).min(room.max(40));
        let gap = if more > 0 { 14 } else { 0 };
        let r = rect(16, 16, 44 + n + gap + more + 16, 40);
        self.glass(r);
        let menu = Action::Menu(super::Menu::Main);
        self.flat(rect(18, 18, 38, 36), Icon::Menu, menu, false);
        label(self.c, self.f, &title, 62, 41, 13., theme.ink, n + 2);
        let x = 62 + n + gap;
        label(self.c, self.f, count, x, 41, TEXT, theme.muted, more + 4);

        self.glass(bar);
        let (x, y, width) = (bar.x(), bar.y(), bar.width() as i32);
        let (now, end) = time(p);
        let side = measure(self.f, &now, 13.).max(measure(self.f, &end, 13.)) + 30;
        label(self.c, self.f, &now, x + 18, y + 26, 13., theme.ink, side);
        let n = measure(self.f, &end, 13.);
        let right = x + width - 18 - n;
        label(self.c, self.f, &end, right, y + 26, 13., theme.ink, n + 4);
        self.position((x + side, width - 2 * side, y + 6), p);
        let y = y + 60;
        self.volume(x + 12, y, 92, p);
        let middle = x + width / 2;
        let play = if p.playing { Icon::Pause } else { Icon::Play };
        for (dx, size, icon, key) in [
            (-64, 36, Icon::Previous, K::P),
            (-22, 44, play, K::Space),
            (28, 36, Icon::Next, K::N),
        ] {
            let r = rect(middle + dx, y - size / 2, size, size);
            self.flat(r, icon, Action::Key(key), false)
        }
        let x = x + width - 12;
        self.captions(rect(x - 156, y - 18, 36, 36), p);
        for (dx, icon, a, active) in [
            (
                117,
                Icon::Queue,
                Action::ToggleQueue,
                ui.over == Some(false),
            ),
            (78, Icon::Details, Action::Details, ui.over == Some(true)),
            (39, Icon::Leave, Action::Key(K::F), false),
        ] {
            self.flat(rect(x - dx, y - 18, 36, 36), icon, a, active)
        }
        // Playing or paused shows on the button already.
        let status = status(p);
        if !matches!(status.as_str(), "Playing" | "Paused") && ui.capture.tile.is_none() {
            let n = measure(self.f, &status, TEXT).min(w - 80);
            let r = rect((w - n) / 2 - 14, bar.y() - 40, n + 28, 30);
            look::glass(self.c, r);
            let color = if notable(p) { theme.warn } else { theme.ink };
            let (x, y) = (r.x() + 14, r.y() + 19);
            label(self.c, self.f, &status, x, y, TEXT, color, n + 4)
        }
        scroll
    }
    /// One line of a menu. Long gaps separate a value or key from the name.
    fn entry(&mut self, r: Rect, s: &str, a: Action, active: bool) {
        let theme = self.theme;
        if r.contains_point(self.mouse) {
            fill(self.c, r, theme.selection)
        }
        if active {
            look::tick(self.c, r.x() + 9, r.center().y, theme.accent)
        }
        let width = r.width() as i32;
        let y = r.center().y + 4;
        let (name, more) = s.split_once("    ").unwrap_or((s, ""));
        let more = more.trim();
        let n = measure(self.f, more, TEXT).min(width / 2);
        label(
            self.c,
            self.f,
            name.trim(),
            r.x() + 26,
            y,
            TEXT,
            theme.ink,
            width - 40 - n,
        );
        label(
            self.c,
            self.f,
            more,
            r.right() - n - 12,
            y,
            TEXT,
            theme.muted,
            n + 4,
        );
        self.buttons.push((r, a))
    }
    /// What the current file is, in the side panel.
    fn details(&mut self, x: i32, y: i32, w: i32, h: i32, p: &Player) -> usize {
        let theme = self.theme;
        let Some(d) = p.facts() else {
            let text = if p.loader.busy() {
                "Reading…"
            } else {
                "No file is open"
            };
            label(
                self.c,
                self.f,
                text,
                x + 14,
                y + 22,
                TEXT,
                theme.muted,
                w - 28,
            );
            return 0;
        };
        self.button(rect(x + w - 82, y + 5, 70, 24), "Copy", Action::Copy, false);
        const NAME: i32 = 110;
        let mut lines: Vec<(bool, &str, String)> = vec![];
        for s in &d.sections {
            if !lines.is_empty() {
                lines.push((false, "", String::new()))
            }
            lines.push((true, "", s.title.to_uppercase()));
            for (name, value) in &s.rows {
                let mut name = name.as_str();
                for part in wrap(self.f, value, TEXT, w - NAME - 30) {
                    lines.push((false, name, part));
                    name = ""
                }
            }
        }
        let title = d.get("File", "Name").unwrap_or("File details");
        label(
            self.c,
            self.f,
            title,
            x + 14,
            y + 21,
            TEXT,
            theme.name,
            w - 104,
        );
        look::line(self.c, (x, y + 34), (x + w, y + 34), theme.edge);
        let (y, h) = (y + 34, h - 34);
        let rows = ((h - 10) / 18).max(1) as usize;
        let scroll = p.ui.scroll.min(lines.len().saturating_sub(rows));
        for (i, (head, name, value)) in lines.iter().skip(scroll).take(rows).enumerate() {
            let y = y + 18 + i as i32 * 18;
            if *head {
                label(self.c, self.f, value, x + 14, y, 11., theme.muted, w - 28);
                look::line(self.c, (x + 14, y + 5), (x + w - 15, y + 5), theme.edge);
                continue;
            }
            label(self.c, self.f, name, x + 14, y, TEXT, theme.muted, NAME - 6);
            label(
                self.c,
                self.f,
                value,
                x + NAME + 14,
                y,
                TEXT,
                theme.ink,
                w - NAME - 20,
            )
        }
        self.scrollbar(rect(x + w - 8, y + 2, 6, h - 4), scroll, rows, lines.len());
        scroll
    }
    fn scrollbar(&mut self, r: Rect, first: usize, shown: usize, all: usize) {
        if all <= shown {
            return;
        }
        let h = r.height() as i32;
        let size = (h * shown as i32 / all as i32).max(16);
        let top = (h - size) * first as i32 / (all - shown) as i32;
        fill(
            self.c,
            rect(r.x(), r.y() + top, r.width() as i32, size),
            self.theme.edge,
        )
    }
}
#[cfg(test)]
pub(super) fn draw(c: &mut WindowCanvas, f: &Font, p: &mut Player) -> Result<(), String> {
    let creator = c.texture_creator();
    present(&mut Surface::new(&creator), c, f, p)
}
pub(super) fn present(
    surface: &mut Surface,
    c: &mut WindowCanvas,
    f: &Font,
    p: &mut Player,
) -> Result<(), String> {
    let (w, h) = zoom::size(c)?;
    if w < 100 || h < 100 {
        return Ok(());
    }
    c.set_draw_color(BG);
    c.clear();
    let menu_changed = p.ui.menu == Some(super::Menu::Disc)
        && p.ui.disc_picture.as_mut().is_some_and(|pic| pic.tick());
    p.ui.pills[0].aim(p.ui.layout as usize);
    p.ui.pills[1].aim(p.sound.fine as usize);
    p.ui.pills[2].aim(p.sound.dynamics);
    let ui = &p.ui;
    let full = ui.full;
    // Controls over a picture are dark in either look.
    let theme = if full {
        look::floating(ui.history.accent)
    } else {
        ui.history.look.theme(ui.history.accent)
    };
    let accent = theme.accent;
    let hidden = ui.hidden || full;
    let top = if hidden { 0 } else { 56 };
    let bottom = if hidden { h } else { h - 112 };
    let show = !hidden && (!ui.collapsed || ui.facts);
    let compact = ui.layout == Layout::Compact && show;
    let side = if show && ui.layout == Layout::Split {
        300
    } else {
        0
    };
    let vh = if compact {
        ((bottom - top) / 3).max(110)
    } else {
        bottom - top
    };
    let film = rect(0, top, w - side, vh);
    c.set_viewport(zoom::area(film));
    let bar = floating_bar(w, h);
    let lift = if full && !ui.hidden { h - bar.y() } else { 0 };
    stage(surface, c, f, p, w - side, vh, lift, theme)?;
    if std::mem::take(&mut surface.failed) {
        // The program does not work here. SDL can still do its part.
        p.ui.card = bear_player::Card::Fixed;
        surface.program = None;
        if let Some(m) = &mut p.media {
            m.keep_planes(p.ui.card)
        }
        stage(surface, c, f, p, w - side, vh, lift, theme)?
    }
    c.set_viewport(None);
    p.ui.film = Some(film);
    p.ui.covers.clear();
    let ui = &p.ui;
    let mut b = Bar {
        c,
        f,
        buttons: vec![],
        covers: vec![],
        head: None,
        offset: ui.offset,
        mouse: ui.mouse,
        theme,
    };
    // A question about a playlist has to be seen.
    if ui.hidden && ui.menu != Some(Menu::Playlist) {
        b.changed_volume(w, p);
        p.ui.buttons.clear();
        p.ui.titles.clear();
        c.present();
        return Ok(());
    }
    let (mut places, mut titles) = (vec![], vec![]);
    let mut scroll = ui.scroll;
    let track;
    if full {
        scroll = b.floating(w, h, p);
        b.changed_volume(w, p);
        let seek = b.buttons.iter().find(|b| matches!(b.1, Action::Seek));
        track = seek.map_or((0, 1, 0), |(r, _)| {
            (r.x() + 8, r.width() as i32 - 16, r.y())
        });
        places.extend(TITLES.map(|(menu, _)| (menu, 16)));
        places.push((super::Menu::Main, 16))
    } else {
        fill(b.c, rect(0, 0, w, 56), theme.chrome);
        look::line(b.c, (0, 27), (w, 27), theme.edge);
        look::line(b.c, (0, 55), (w, 55), theme.edge);
        let mut x = 4;
        let open = ui.menu.map(home);
        for (menu, name) in TITLES {
            let r = rect(x, 1, measure(f, name, TEXT) + 18, 26);
            places.push((menu, x));
            titles.push((r, menu));
            if open == Some(menu) {
                fill(b.c, r, theme.selection)
            } else if r.contains_point(ui.mouse) {
                fill(b.c, r, theme.hover)
            }
            label(b.c, f, name, x + 9, 18, TEXT, theme.ink, r.width() as i32);
            x += r.width() as i32;
            b.buttons.push((r, Action::Menu(menu)))
        }
        if let Some(path) = p.list.get(p.idx) {
            let name = filename(path);
            let n = measure(f, &name, TEXT).min(w - x - 40);
            label(b.c, f, &name, w - n - 12, 18, TEXT, theme.name, n + 4)
        }
        let views = [
            (Some(Icon::Split), "Split", Action::View(Layout::Split)),
            (Some(Icon::Cinema), "Cinema", Action::View(Layout::Cinema)),
            (
                Some(Icon::Compact),
                "Compact",
                Action::View(Layout::Compact),
            ),
        ];
        b.switch((6, 29, 25), &views, None, &ui.pills[0]);
        let n = measure(f, "Details", TEXT) + 40;
        b.tab(
            w - n,
            28,
            Icon::Details,
            "Details",
            Action::Details,
            ui.facts,
        );
        let n = n + measure(f, "Queue", TEXT) + 40;
        let queue = show && !ui.facts;
        b.tab(w - n, 28, Icon::Queue, "Queue", Action::ToggleQueue, queue);
        if show {
            let (x, y, width) = if compact {
                (0, top + vh, w)
            } else {
                (w - 300, top, 300)
            };
            fill(b.c, rect(x, y, width, bottom - y), theme.panel);
            if compact {
                look::line(b.c, (x, y), (x + width, y), theme.edge)
            } else {
                look::line(b.c, (x, y), (x, bottom), theme.edge)
            }
            if ui.facts {
                scroll = b.details(x, y, width, bottom - y, p)
            } else {
                b.queue(x, y, width, bottom, p)
            }
        }
        fill(b.c, rect(0, bottom, w, 112), theme.chrome);
        look::line(b.c, (0, bottom), (w, bottom), theme.edge);
        look::line(b.c, (0, bottom + 84), (w, bottom + 84), theme.edge);
        track = (20, w - 40, bottom);
        b.position(track, p);
        let mut x = 14;
        let play = if p.playing { Icon::Pause } else { Icon::Play };
        for (icon, key, active) in [
            (Icon::Previous, K::P, false),
            (play, K::Space, false),
            (Icon::Next, K::N, false),
            (Icon::Stop, K::S, false),
            (Icon::Shuffle, K::X, ui.shuffle),
            (Icon::Repeat, K::R, p.repeat || ui.repeat_all),
        ] {
            let size = if key == K::Space { 40 } else { 32 };
            if key == K::X {
                look::line(b.c, (x + 5, bottom + 42), (x + 5, bottom + 66), theme.edge);
                x += 12
            }
            let r = rect(x, bottom + 54 - size / 2, size, size);
            b.flat(r, icon, Action::Key(key), active);
            if key == K::R && p.repeat {
                label(b.c, f, "1", x + 25, bottom + 66, 10., theme.on_chip, 8)
            }
            x += size + 2
        }
        b.captions(rect(x, bottom + 38, 32, 32), p);
        x += 44;
        let (now, end) = time(p);
        let time = format!("{now} / {end}");
        label(b.c, f, &time, x, bottom + 59, 14., theme.ink, w - 200 - x);
        let r = rect(w - 46, bottom + 38, 32, 32);
        b.flat(r, Icon::Full, Action::Key(K::F), false);
        b.volume(w - 190, bottom + 54, 92, p);
        let status = status(p);
        let mut parts = vec![];
        if let Some(d) = p.loader.details() {
            let short = |s: &String| s.split(" (").next().unwrap_or_default().to_string();
            parts.extend(d.summary.iter().map(short))
        }
        if p.media.as_ref().is_some_and(|m| m.audio_tracks() > 1) {
            parts.push(format!("Track {}", ui.audio_index + 1))
        }
        if p.delay.abs() > 0.01 {
            parts.push(format!("Captions {:+.1} s", p.delay))
        }
        if p.speed != 1. {
            parts.push(format!("{:.2}×", p.speed))
        }
        if p.diagnostics {
            parts.clear()
        }
        parts.push(VERSION.into());
        let mut end = w - 8;
        for part in parts.iter().rev() {
            let n = measure(f, part, TEXT);
            if end - n < w / 2 {
                break;
            }
            label(
                b.c,
                f,
                part,
                end - n - 8,
                bottom + 103,
                TEXT,
                theme.muted,
                n + 4,
            );
            end -= n + 17;
            look::line(b.c, (end, bottom + 90), (end, bottom + 106), theme.edge)
        }
        label(
            b.c,
            f,
            &status,
            14,
            bottom + 103,
            TEXT,
            if notable(p) { theme.warn } else { theme.muted },
            end - 22,
        );
    }
    let below = if full { 62 } else { 28 };
    // Pictures of other positions stand on the seek bar.
    let floor = if full { track.2 - 6 } else { bottom };
    if let Some(tile) = &ui.capture.tile
        && w >= 260
        && h >= 300
    {
        let x = (ui.mouse.0 - 112).clamp(8, w - 232);
        let creator = b.c.texture_creator();
        let mut tex = creator
            .create_texture_streaming(PixelFormatEnum::RGB24, 224, 126)
            .map_err(|e| e.to_string())?;
        upload(&mut tex, &tile.data, 224 * 3)?;
        fill(b.c, rect(x - 3, floor - 160, 230, 156), theme.panel);
        look::frame(b.c, rect(x - 4, floor - 161, 232, 158), theme.edge);
        let place = rect(x, floor - 157, 224, 126);
        b.c.copy(&tex, None, zoom::area(place))?;
        label(
            b.c,
            f,
            &clock(tile.time),
            x + 92,
            floor - 13,
            TEXT,
            theme.ink,
            144,
        );
    }
    if let Some(menu) = ui.menu {
        use Action::*;
        use dials::{Dial, Side};
        use files::Dialog as D;
        let mut items = Vec::<(String, Action, bool)>::new();
        let mut item = |s: &str, a| items.push((s.into(), a, false));
        let x = match menu {
            super::Menu::Main => {
                for (menu, name) in TITLES {
                    item(&format!("{name}    ›"), Menu(menu))
                }
                0
            }
            super::Menu::Tabs => {
                let shown = ui.lib.place();
                for (i, (name, n)) in ui.lib.tabs(p.list.len()).into_iter().enumerate() {
                    let row = format!("{name}    {}", queue::files(n));
                    items.push((row, Tab(Some(i)), i == shown))
                }
                items.push((String::new(), Keep, false));
                items.push(("New queue    Ctrl+T".into(), Tab(None), false));
                0
            }
            super::Menu::AddTo => {
                item("Files…    Ctrl+A", Dialog(D::Add));
                item("Folder…", Dialog(D::AddFolder));
                item("Network address…", AddAddress);
                0
            }
            super::Menu::Library => {
                item("Sort and filter    ›", Beside(Side::Sort));
                item("Save as playlist…    Ctrl+S", Dialog(D::Save));
                item("Saved playlists    ›", Beside(Side::Saved));
                item("Bookmarks    ›", Beside(Side::Marks));
                items.push((
                    "Watch this folder for new files".into(),
                    Watch,
                    ui.watch.root.is_some(),
                ));
                items.push((String::new(), Keep, false));
                items.push(("Remove the playing file    Delete".into(), Remove, false));
                items.push(("Remove all files".into(), Clear, false));
                0
            }
            super::Menu::Saved => {
                if ui.lib.saved.is_empty() {
                    item("No saved playlists", Hide)
                }
                for (i, p) in ui.lib.saved.iter().enumerate() {
                    item(&filename(p), Saved(i))
                }
                w - 332
            }
            super::Menu::Marks => {
                if ui.lib.marks.is_empty() {
                    item("No bookmarks", Hide)
                }
                for (i, (name, _, t)) in ui.lib.marks.iter().enumerate() {
                    item(&format!("{}  {}", clock(*t), name), Mark(i))
                }
                w - 332
            }
            super::Menu::Search => {
                item(&format!("Filter   {}_", ui.lib.query), Hide);
                item("Enter to apply · Escape to clear", Hide);
                12
            }
            super::Menu::Name | super::Menu::Bookmark => {
                item(
                    &format!("Name    {}_", ui.lib.input),
                    Store(menu == super::Menu::Bookmark),
                );
                item("Save    Enter", Store(menu == super::Menu::Bookmark));
                w - 332
            }
            super::Menu::Playlist => {
                if let Some(request) = &ui.pending_playlist {
                    item("Allow network entries in this playlist?", Keep);
                    item(&request.description(), Keep);
                    item("Connections can reveal your IP address.", Keep);
                    if request.has_local() {
                        item(
                            "Open local files only    Enter",
                            Playlist(playlist::Choice::Local),
                        );
                    }
                    item("Cancel    Esc", Hide);
                    item(
                        "Allow network entries this time",
                        Playlist(playlist::Choice::Allow),
                    );
                }
                titles.clear();
                0
            }
            super::Menu::Network => {
                let tail = ui
                    .url
                    .chars()
                    .rev()
                    .take(34)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<String>();
                item(
                    if tail.is_empty() {
                        "Type or paste URL    Ctrl+V"
                    } else {
                        "Network address"
                    },
                    Menu(super::Menu::Network),
                );
                item(&format!("{tail}_"), Connect(false));
                item(
                    if ui.append {
                        "Add to the queue     Enter"
                    } else {
                        "Open media     Enter"
                    },
                    Connect(false),
                );
                item("Live radio     Ctrl+Enter", Connect(true));
                item(
                    &format!("Receive buffer    {} KiB", [256, 1024, 4096, 64][ui.buffer]),
                    Buffer,
                );
                item("Cancel    Esc", Hide);
                94
            }
            super::Menu::Servers => {
                item("Refresh media servers", Browse(None));
                if ui.servers.back() {
                    item("‹ Back", Back)
                }
                if !ui.servers.status().is_empty() {
                    item(ui.servers.status(), Hide)
                }
                for (i, title) in ui.servers.titles().enumerate() {
                    item(title, Browse(Some(i)))
                }
                94
            }
            super::Menu::Defaults => {
                b.defaults(w, h, &ui.defaults);
                // It covers the menu bar.
                titles.clear();
                (p.ui.buttons, p.ui.titles) = (b.buttons, titles);
                b.c.present();
                return Ok(());
            }
            super::Menu::Updates => {
                item(concat!("Installed   ", env!("CARGO_PKG_VERSION")), Hide);
                item(&ui.updates.message, Hide);
                if ui.updates.tag().is_some() {
                    item("Open installer and quit", InstallUpdate);
                }
                if !ui.updates.busy() {
                    item("Check again", CheckUpdate);
                }
                item("Close    Esc", Hide);
                94
            }
            super::Menu::Files => {
                item("Open files…    Ctrl+O", Dialog(D::Open));
                item("Open folder…    Ctrl+D", Dialog(D::Folder));
                item("Add files to the queue…    Ctrl+A", Dialog(D::Add));
                item("Open from    ›", Beside(Side::From));
                item("", Keep);
                item("This file    ›", Beside(Side::This));
                item("Queue and playlists    ›", Beside(Side::Lists));
                item("", Keep);
                item("Default apps…", Menu(super::Menu::Defaults));
                item("Check for updates…", CheckUpdate);
                items.push((
                    "Scan before playback".into(),
                    Scan,
                    crate::antivirus::enabled(),
                ));
                0
            }
            super::Menu::View => {
                // The views differ in the window only.
                let views = [
                    ("Split    1", Layout::Split),
                    ("Cinema    2", Layout::Cinema),
                    ("Compact    3", Layout::Compact),
                ];
                for (name, v) in views.into_iter().filter(|_| !full) {
                    items.push((name.into(), View(v), ui.layout == v))
                }
                let (queue, facts) = if full {
                    (ui.over == Some(false), ui.over == Some(true))
                } else {
                    (show && !ui.facts, ui.facts)
                };
                items.push(("Queue    Q".into(), ToggleQueue, queue));
                items.push(("File details    Ctrl+I".into(), Details, facts));
                for v in Look::ALL {
                    items.push((
                        format!("{} colours", v.name()),
                        SelectLook(v),
                        v == ui.history.look,
                    ))
                }
                items.push(("Accent colour…".into(), Menu(super::Menu::Color), false));
                items.push(("Interface size…".into(), Menu(super::Menu::Size), false));
                items.push(("Full screen    F".into(), Key(K::F), full));
                items.push((
                    "Picture in picture    Y".into(),
                    Key(K::Y),
                    ui.pip.is_some(),
                ));
                let top = b.c.window().is_always_on_top();
                items.push(("Always on top    U".into(), Key(K::U), top));
                items.push((
                    "Playback statistics    F3".into(),
                    Key(K::F3),
                    p.diagnostics,
                ));
                0
            }
            super::Menu::Play => {
                item(
                    if p.playing {
                        "Pause    Space"
                    } else {
                        "Play    Space"
                    },
                    Key(K::Space),
                );
                item("Stop    S", Key(K::S));
                item("Next    N", Key(K::N));
                item("Previous    P", Key(K::P));
                item("Chapters…    J", Menu(super::Menu::Chapters));
                item("Next picture    .", Key(K::Period));
                item("Previous picture    ,", Key(K::Comma));
                item("Faster    =", Key(K::Equals));
                item("Slower    -", Key(K::Minus));
                if !p.media.as_ref().is_some_and(|m| m.live) {
                    item("Loop from here    [", Key(K::LeftBracket));
                    item("Loop until here    ]", Key(K::RightBracket));
                }
                item("Clear loop    \\", Key(K::Backslash));
                items.push(("Shuffle    X".into(), Key(K::X), ui.shuffle));
                let repeat = if p.repeat {
                    "one"
                } else if ui.repeat_all {
                    "all"
                } else {
                    "off"
                };
                items.push((
                    format!("Repeat    {repeat}    R"),
                    Key(K::R),
                    p.repeat || ui.repeat_all,
                ));
                items.push(("Skip missing parts".into(), SkipMissing, ui.history.skip));
                0
            }
            super::Menu::Continue => {
                for (i, (path, time)) in ui.history.recent.iter().enumerate().filter(|v| v.1.1 > 0.)
                {
                    item(
                        &format!("{}    {}", filename(path), clock(*time)),
                        Recent(i),
                    );
                }
                if !ui.history.recent.iter().any(|v| v.1 > 0.) {
                    item("No unfinished tracks", Hide)
                }
                163
            }
            super::Menu::Recent => {
                let keep = ui.history.keep;
                items.push((
                    "Remember recently played files".into(),
                    Remember(!keep),
                    keep,
                ));
                if keep {
                    for (i, (name, time)) in ui.history.recent.iter().enumerate() {
                        items.push((
                            format!("{}    {}", filename(name), clock(*time)),
                            Recent(i),
                            false,
                        ))
                    }
                    items.push((
                        "Continue watching…".into(),
                        Menu(super::Menu::Continue),
                        false,
                    ));
                    items.push(("Clear the list".into(), Forget, false))
                } else {
                    items.push(("No list is kept while this is off".into(), Hide, false));
                    if ui.history.leftover {
                        items.push((
                            "Delete the list of an earlier version".into(),
                            Forget,
                            false,
                        ))
                    }
                }
                0
            }
            super::Menu::Sound => {
                let x = places.iter().find(|p| p.0 == super::Menu::Audio);
                let x = x.map_or(0, |p| p.1).min(w - 488);
                // The controls below stay in use.
                b.buttons.push((rect(0, 0, w, floor), Hide));
                b.sound(x, below, h, p);
                p.ui.scroll = scroll;
                p.ui.offset = b.offset;
                p.ui.track = track;
                (p.ui.buttons, p.ui.titles) = (b.buttons, titles);
                b.c.present();
                return Ok(());
            }
            super::Menu::Devices => {
                for (n, label) in [
                    (0, "As many as there are speakers"),
                    (1, "Mono"),
                    (2, "Stereo"),
                    (6, "5.1, also for stereo sound"),
                    (8, "7.1, also for stereo sound"),
                ] {
                    items.push((label.into(), Channels(n), p.audio.wanted() == n));
                }
                items.push(("Default output".into(), Device(None), p.device.is_none()));
                for (i, name) in ui.output_devices.iter().enumerate() {
                    let active = p.device.as_ref() == Some(name);
                    items.push((name.clone(), Device(Some(i)), active));
                }
                w - 332
            }
            super::Menu::Audio => {
                item(&format!("Crossfade    {} s    Z", p.fade), Key(K::Z));
                item("Equalizer and effects…", Menu(super::Menu::Sound));
                item("Output and channels…", Menu(super::Menu::Devices));
                let count = p.media.as_ref().map_or(0, Playback::audio_tracks);
                if count == 0 {
                    item("No audio tracks", Hide)
                }
                for i in 0..count {
                    items.push((
                        format!("Audio track {}", i + 1),
                        Audio(i),
                        i == ui.audio_index,
                    ))
                }
                w - 332
            }
            super::Menu::Style => {
                for (name, setting) in ui.sub.settings() {
                    item(&name, Style(setting))
                }
                w - 332
            }
            super::Menu::Secondary => {
                item("Off", Second(None));
                for (i, (name, _)) in ui.captions.iter().enumerate() {
                    if i != ui.caption {
                        items.push((name.clone(), Second(Some(i)), ui.sub.second == Some(i)))
                    }
                }
                w - 332
            }
            super::Menu::Find | super::Menu::Align => {
                let sync = menu == super::Menu::Align;
                let query = ui.sub.query.to_lowercase();
                item(
                    &format!(
                        "{}   {}_",
                        if sync { "Sync cue" } else { "Find" },
                        ui.sub.query
                    ),
                    Hide,
                );
                for (i, (t, _, s)) in p
                    .cues
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.2.to_lowercase().contains(&query))
                    .take(4096)
                {
                    item(
                        &format!("{}   {}", clock(*t), captions::plain(s).replace('\n', " ")),
                        if sync { Sync(i) } else { Jump(i) },
                    );
                }
                w - 332
            }
            super::Menu::Subtitles => {
                item("Appearance…", Menu(super::Menu::Style));
                item("Second track…", Menu(super::Menu::Secondary));
                item("Find text…    F4", Menu(super::Menu::Find));
                item("Sync cue to current time…", Menu(super::Menu::Align));
                item("Load subtitles…", Dialog(D::Subtitle));
                item(if p.cc { "Turn off" } else { "Turn on" }, Key(K::C));
                for (i, (name, _)) in ui.captions.iter().enumerate() {
                    items.push((name.clone(), Subtitle(i), p.cc && ui.caption == i))
                }
                w - 332
            }
            super::Menu::Chapters => {
                if let Some(m) = p.media.as_ref().filter(|m| !m.chapters.is_empty()) {
                    let n = m.chapters.partition_point(|(t, _)| *t <= p.pos);
                    for (i, (t, title)) in m.chapters.iter().enumerate() {
                        items.push((format!("{}   {}", clock(*t), title), Chapter(i), i + 1 == n))
                    }
                } else {
                    item("No chapters", Hide)
                }
                w - 332
            }
            super::Menu::Disc => {
                item("Current chapters", Menu(super::Menu::Chapters));
                for (i, (name, _, _)) in ui.disc.iter().enumerate() {
                    item(name, DiscButton(i))
                }
                for (i, path) in p
                    .list
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.extension().is_some_and(|e| e == "dvd"))
                {
                    item(&filename(path), Track(i))
                }
                w - 332
            }
            super::Menu::Video => {
                if p.list
                    .get(p.idx)
                    .is_some_and(|p| p.extension().is_some_and(|e| e == "dvd"))
                {
                    item("DVD menu…", Menu(super::Menu::Disc))
                }
                item("Tools", Keep);
                item(
                    if ui.compare.active() {
                        "Close comparison    F7"
                    } else {
                        "Compare video…    F7"
                    },
                    Key(K::F7),
                );
                item("Frame inspector    F10", Key(K::F10));
                item("Save frame PNG    F8", Key(K::F8));
                item("Save contact sheet    F9", Key(K::F9));
                item(
                    &format!("Slideshow    {} s    I", p.loader.seconds()),
                    Key(K::I),
                );
                item("Picture", Keep);
                items.extend(ui.picture.menu());
                let mut item = |s: &str, a| items.push((s.into(), a, false));
                item(
                    &format!("Deinterlace    {}    D", ui.adaptive.name()),
                    Key(K::D),
                );
                item("Zoom", Slide(Dial::Zoom));
                for (i, name) in ["Brightness", "Contrast", "Saturation", "Gamma"]
                    .into_iter()
                    .enumerate()
                {
                    item(name, Slide(Dial::Tone(i)))
                }
                item("Reset picture", Adjust(picture::Adjustment::Reset));
                if ui.card != bear_player::Card::Nothing {
                    item("Graphics card", Keep);
                    items.push(("Colours on the graphics card".into(), Card, ui.history.card));
                    items.push(decode_option(
                        crate::engine::isolated::enabled(),
                        ui.history.decode,
                    ))
                }
                w - 332
            }
            super::Menu::Size => {
                let own = ui.history.size;
                items.push(("As the desktop".into(), Size(None), own.is_none()));
                for v in zoom::SIZES {
                    items.push((format!("{v}%"), Size(Some(v)), own == Some(v)))
                }
                w - 332
            }
            super::Menu::Color => {
                items.push(("Blue".into(), Accent(None), ui.history.accent.is_none()));
                for (i, s) in ["Amber", "Mint", "Sky", "Violet", "Rose", "Lime"]
                    .iter()
                    .enumerate()
                {
                    items.push((s.to_string(), Accent(Some(i)), Some(i) == ui.history.accent))
                }
                w - 332
            }
        };
        use super::Menu as M;
        if full && TITLES.iter().any(|t| t.0 == menu) {
            items.insert(0, ("‹ Menu".into(), Menu(M::Main), false))
        }
        let home = home(menu);
        let home = places.iter().find(|p| p.0 == home).map(|p| p.1);
        let tallness = items.iter().enumerate().map(|(i, r)| tall(r, i == 0));
        let tallness = tallness.sum::<i32>() + 8;
        let own = queue::owns(menu, ui);
        let [left, top, wide] = queue::place(menu, b.head, (w, h), tallness);
        let (x, y) = match home {
            _ if menu == M::Playlist => (((w - 358) / 2).max(0), ((h - tallness) / 2).max(0)),
            _ if own => (left, top),
            Some(x) => (x.min(w - 326), below),
            None if menu == M::Disc => (x, 54),
            None => (w - 326, 90),
        };
        let room = h - y - 14;
        // How many rows from there on have a place.
        let fit = |from: usize| {
            let mut left = room;
            let rows = items.iter().enumerate().skip(from).take_while(|(i, row)| {
                left -= tall(row, *i == 0);
                left >= 0
            });
            rows.count().max(1)
        };
        let mut page = ui.page.min(items.len().saturating_sub(1));
        while page > 0 && page - 1 + fit(page - 1) >= items.len() {
            page -= 1
        }
        if ui.reveal
            && let Some(focus) = ui.focus
            && let Some(i) = items
                .iter()
                .position(|v| matches!(v.1, Slide(d) if d == focus))
        {
            page = page.min(i);
            while page + fit(page) <= i {
                page += 1
            }
        }
        let rows = fit(page);
        b.buttons.push((rect(0, 0, w, h), Hide));
        if menu == super::Menu::Disc
            && x >= 200
            && h >= 240
            && let Some(pic) = &ui.disc_picture
        {
            let scale =
                ((x - 24) as f64 / pic.width as f64).min((h - 84) as f64 / pic.height as f64);
            let dx = (pic.width as f64 * scale) as i32;
            let dy = (pic.height as f64 * scale) as i32;
            let left = (x - dx) / 2;
            let top = 54 + (h - 54 - dy) / 2;
            fill(b.c, rect(0, 54, x, h - 54), BG);
            let area_for = |[x0, y0, x1, y1]: [usize; 4]| {
                rect(
                    left + (x0 as f64 * scale) as i32,
                    top + (y0 as f64 * scale) as i32,
                    ((x1 - x0) as f64 * scale) as i32,
                    ((y1 - y0) as f64 * scale) as i32,
                )
            };
            let selected = pic
                .buttons
                .iter()
                .find(|bttn| area_for(bttn.1).contains_point(b.mouse))
                .map(|v| v.0);
            if surface.disc.as_ref().map(|p| p.0) != Some(ui.disc_revision) {
                surface.disc = None;
                if let Ok(mut tex) = surface.creator.create_texture_streaming(
                    PixelFormatEnum::RGB24,
                    pic.width as u32,
                    pic.height as u32,
                ) && upload(&mut tex, &pic.composite(selected), pic.width * 3).is_ok()
                {
                    surface.disc = Some((ui.disc_revision, selected, tex));
                }
            } else if let Some((_, old, tex)) = &mut surface.disc
                && (menu_changed || *old != selected)
            {
                if upload(tex, &pic.composite(selected), pic.width * 3).is_ok() {
                    *old = selected;
                } else {
                    surface.disc = None;
                }
            }
            if let Some((_, _, tex)) = &surface.disc
                && b.c
                    .copy(tex, None, zoom::area(rect(left, top, dx, dy)))
                    .is_ok()
            {
                for &(index, bounds) in &pic.buttons {
                    let area = area_for(bounds);
                    let hover = area.contains_point(b.mouse);
                    let color = if hover { accent } else { WHITE };
                    look::frame(b.c, area, color);
                    if hover {
                        let around = rect(
                            area.x() - 1,
                            area.y() - 1,
                            area.width() as i32 + 2,
                            area.height() as i32 + 2,
                        );
                        look::frame(b.c, around, color)
                    }
                    b.buttons.push((area, DiscButton(index)));
                }
            }
        }
        let all = items.len();
        let wide = match menu {
            M::Playlist => 358.min(w),
            _ if own => wide,
            M::Files => 298,
            _ => 318,
        };
        let mut parent = None;
        let area = b.sheet(
            (x, y, wide),
            &items[page..(page + rows).min(all)],
            page == 0,
            p,
        );
        if matches!(menu, M::Files | M::Library)
            && let Some(side) = ui.beside.open
        {
            let row = b.buttons.iter().rev();
            parent = row
                .clone()
                .find(|v| matches!(v.1, Beside(s) if s == side))
                .map(|v| v.0)
        }
        let bar = rect(area.right() - 7, y + 4, 5, area.height() as i32 - 8);
        b.scrollbar(bar, page, rows, all);
        let beside = parent.zip(ui.beside.open).map(|(row_area, side)| {
            let row = |s: &str, a| (s.to_string(), a, false);
            let items = match side {
                Side::From => vec![
                    row("Network address…    Ctrl+N", Menu(M::Network)),
                    row("Local media servers…", Browse(None)),
                ],
                Side::This => vec![
                    row("File details    Ctrl+I", Details),
                    row("Reload    Ctrl+R", Reload),
                    row("Repair", Repair),
                    row("Repair with a healthy file…", Dialog(D::Healthy)),
                    row("Load subtitles…", Dialog(D::Subtitle)),
                ],
                Side::Lists => vec![
                    row("Open playlist…", Dialog(D::Playlist)),
                    row("Save playlist…    Ctrl+S", Dialog(D::Save)),
                    row("Playlists and bookmarks…    Ctrl+L", Menu(M::Library)),
                    row("Remove all files", Clear),
                ],
                Side::Sort => {
                    let mut all = vec![
                        row("Sort by name", Sort(0)),
                        row("Sort in episode order", Sort(1)),
                        row("Group by file type", Sort(2)),
                        row("Reverse the order", Sort(3)),
                        row("Show", Keep),
                    ];
                    let kinds = library::FILTERS.iter().enumerate();
                    all.extend(kinds.map(|(i, s)| (s.to_string(), Filter(i), ui.lib.filter == i)));
                    all
                }
                Side::Saved => vec![
                    row("Open a saved playlist…", Menu(M::Saved)),
                    row("Save the files shown here…", Name(false)),
                    row("Save a smart folder rule…", Name(true)),
                ],
                Side::Marks => vec![
                    row("Bookmark this position…    Ctrl+B", Menu(M::Bookmark)),
                    row("Bookmarks…", Menu(M::Marks)),
                ],
            };
            let tall = items.iter().enumerate().map(|(i, r)| tall(r, i == 0));
            let y = (row_area.y() - 5).min(h - 14 - tall.sum::<i32>());
            // The menu of the queue stands at the right edge of the window.
            let x = if menu == M::Library {
                area.x() - 289
            } else {
                area.right() - 1
            };
            b.sheet((x, y, 290), &items, true, p)
        });
        p.ui.beside.areas = Some((area, beside));
        p.ui.long = rows < all;
        p.ui.reveal = false;
        p.ui.page = page;
    }
    p.ui.scroll = scroll;
    p.ui.offset = b.offset;
    p.ui.track = track;
    (p.ui.buttons, p.ui.titles) = (b.buttons, titles);
    p.ui.covers = b.covers;
    b.c.present();
    Ok(())
}

fn inspect(c: &mut WindowCanvas, f: &Font, p: &Player, m: &Playback, area: Rect) {
    let mode = p.ui.inspector;
    if mode == 0 {
        return;
    }
    let frame = m.shown.unwrap_or_default();
    let mut desc = format!(
        "#{}   {:.3} s   {} × {}   {:.3} fps",
        frame,
        m.timeline.start(frame, m.fps),
        m.w,
        m.h,
        m.fps
    );
    let mut detail = "No AVC block data for this picture".to_string();
    let x = area.x();
    let y = area.y();
    let w = area.width() as i32;
    let h = area.height() as i32;
    if let Some(info) = &m.info {
        let ratio = (m.w * m.h * 3) as f64 / info.bytes.max(1) as f64;
        desc = format!(
            "#{}   {}   {} bit   {} bytes   {:.1}× RGB",
            frame, info.kind, info.depth, info.bytes, ratio
        );
        if !p.ui.picture.aligned() {
            detail = "Reset picture geometry to align the overlay".into()
        } else if !info.blocks.is_empty() {
            let qp =
                info.blocks.iter().map(|v| v.qp as f64).sum::<f64>() / info.blocks.len() as f64;
            detail = format!(
                "{} MBs   mean QP {:.1}   {}",
                info.blocks.len(),
                qp,
                ["", "Frame", "Motion L0 / L1", "QP grid"][mode]
            );
            let scale =
                |a: i32, size: i32, n: usize| ((a as f64 * size as f64 / n as f64).round()) as i32;
            for (i, block) in info.blocks.iter().enumerate() {
                let bx = (i % info.cols * 16) as i32 - info.crop[0] as i32;
                let by = (i / info.cols * 16) as i32 - info.crop[1] as i32;
                if bx >= m.w as i32 || by >= m.h as i32 || bx + 16 <= 0 || by + 16 <= 0 {
                    continue;
                }
                let l = x + scale(bx.max(0), w, m.w);
                let t = y + scale(by.max(0), h, m.h);
                let r = x + scale((bx + 16).min(m.w as i32), w, m.w);
                let b = y + scale((by + 16).min(m.h as i32), h, m.h);
                let cell = rect(l, t, r - l, b - t);
                if mode == 3 {
                    let q = (block.qp.clamp(0, 51) * 5) as u8;
                    look::frame(c, cell, Color::RGB(q, 255 - q, 90))
                }
                if mode == 2 {
                    for (list, v) in block.motion.iter().enumerate() {
                        if let Some([dx, dy]) = v {
                            let a = (l + r) / 2;
                            let z = (t + b) / 2;
                            let u = (a + scale(*dx, w, 4 * m.w)).clamp(x, x + w - 1);
                            let v = (z + scale(*dy, h, 4 * m.h)).clamp(y, y + h - 1);
                            let color = if list == 0 {
                                Color::RGB(58, 244, 239)
                            } else {
                                GOLD
                            };
                            look::line(c, (a, z), (u, v), color)
                        }
                    }
                }
                if cell.contains_point(p.ui.mouse) {
                    look::frame(c, cell, WHITE);
                    let mv = |m: Option<[i32; 2]>| {
                        m.map_or_else(
                            || "–".to_string(),
                            |[u, v]| format!("{:.2},{:.2}", u as f64 / 4., v as f64 / 4.),
                        )
                    };
                    detail = format!(
                        "MB {}   QP {}   {}   L0 {}   L1 {}",
                        i,
                        block.qp,
                        if block.large { "8×8" } else { "4×4" },
                        mv(block.motion[0]),
                        mv(block.motion[1])
                    );
                }
            }
        }
    }
    let baseline = y + (h - 46).max(0);
    fill(c, rect(x, baseline, w, 46), PANEL);
    label(c, f, &desc, x + 6, baseline + 3, 14., WHITE, w - 12);
    label(c, f, &detail, x + 6, baseline + 24, 13., GOLD, w - 12)
}
